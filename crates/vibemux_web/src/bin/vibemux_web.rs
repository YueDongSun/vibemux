#![forbid(unsafe_code)]
//! Single operator-started process; no daemon autostart or canonical writes.
use std::{sync::Arc, time::Duration};
use tokio::sync::{RwLock, watch};
#[cfg(feature = "push")]
use vibemux_web::push::PushService;
use vibemux_web::{
    config::WebConfig,
    console_model::ConsoleSnapshot,
    console_poller::ConsolePoller,
    control_bridge::{BridgePoller, BridgeSnapshot},
    local_page::LocalPageAccess,
    private_state::InstanceLease,
    server::{RouterSettings, build_router},
};

struct Prepared {
    config: WebConfig,
    instance_token: String,
    paths: vibemuxd::process::DaemonPaths,
    lease: InstanceLease,
    #[cfg(feature = "push")]
    push: Arc<PushService>,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let project_root = std::env::args_os()
        .nth(1)
        .map(std::path::PathBuf::from)
        .unwrap_or(std::env::current_dir()?);
    let prepared = tokio::task::spawn_blocking(
        move || -> Result<_, Box<dyn std::error::Error + Send + Sync>> {
            let project_root = std::fs::canonicalize(project_root)?;
            let Some(config) = WebConfig::load(&project_root)? else {
                return Ok(None);
            };
            let instance_token = config.instance_token.resolve()?;
            let paths = vibemuxd::process::DaemonPaths::from_project_root(&project_root)?;
            let lease = InstanceLease::acquire(&project_root)?;
            #[cfg(feature = "push")]
            let push = Arc::new(PushService::startup(
                &lease.state_dir,
                config.push_allowed_hosts.clone(),
                config.vapid_subject.clone(),
                &instance_token,
            )?);
            Ok(Some(Prepared {
                config,
                instance_token,
                paths,
                lease,
                #[cfg(feature = "push")]
                push,
            }))
        },
    )
    .await?
    .map_err(|_| "web_startup_failed")?;
    let Some(prepared) = prepared else {
        eprintln!("web_disabled");
        return Ok(());
    };
    let Prepared {
        config,
        instance_token,
        paths,
        lease: _lease,
        #[cfg(feature = "push")]
        push,
    } = prepared;
    let snapshot_state = Arc::new(RwLock::new(BridgeSnapshot::default()));
    let console_state = Arc::new(RwLock::new(ConsoleSnapshot::waiting()));
    let listener = tokio::net::TcpListener::bind(config.bind_address)
        .await
        .map_err(|_| "web_loopback_bind_failed")?;
    let address = listener
        .local_addr()
        .map_err(|_| "web_loopback_bind_failed")?;
    let local_page = if config.local_page_without_token {
        Some(LocalPageAccess::for_listener(address)?)
    } else {
        None
    };
    let poll_interval = Duration::from_secs(config.poll_seconds);
    let poller =
        BridgePoller::new(paths.clone(), poll_interval).with_task_links(config.task_links)?;
    let console_poller = ConsolePoller::new(paths, poll_interval);
    #[cfg(feature = "push")]
    let router = build_router(
        snapshot_state.clone(),
        console_state.clone(),
        push.clone(),
        RouterSettings {
            instance_token,
            enrollment_url: config.enrollment_url,
            local_page,
        },
    );
    #[cfg(not(feature = "push"))]
    let router = build_router(
        snapshot_state.clone(),
        console_state.clone(),
        RouterSettings {
            instance_token,
            enrollment_url: config.enrollment_url,
            local_page,
        },
    );
    eprintln!(
        "web_listening address={address} local_page_without_token={}",
        config.local_page_without_token
    );
    let (stop_tx, stop_rx) = watch::channel(false);
    let (snapshot_rev_tx, _snapshot_rev_rx) = watch::channel(0_u64);
    let bridge_task = tokio::spawn(poller.run_with_notifier(
        snapshot_state.clone(),
        snapshot_rev_tx,
        stop_rx.clone(),
    ));
    let console_task = tokio::spawn(console_poller.run(console_state, stop_rx.clone()));
    #[cfg(feature = "push")]
    let push_task =
        tokio::spawn(push.run_with_signal(snapshot_state, _snapshot_rev_rx, stop_rx.clone()));
    let mut http_stop = stop_rx;
    let mut http_task = tokio::spawn(async move {
        axum::serve(listener, router)
            .with_graceful_shutdown(async move {
                while !*http_stop.borrow() {
                    if http_stop.changed().await.is_err() {
                        break;
                    }
                }
            })
            .await
    });
    let mut http_finished = false;
    let outcome = tokio::select! {
        result=tokio::signal::ctrl_c()=>result.map_err(|_|"web_shutdown_signal_failed"),
        result=&mut http_task=>{http_finished=true;match result {Ok(Ok(()))=>Ok(()),_=>Err("web_http_failed")}},
    };
    stop_tx.send_replace(true);
    let joined = tokio::time::timeout(Duration::from_secs(45), async {
        bridge_task.await.map_err(|_| "web_bridge_failed")?;
        console_task.await.map_err(|_| "web_console_failed")?;
        #[cfg(feature = "push")]
        push_task.await.map_err(|_| "web_push_failed")?;
        if !http_finished {
            http_task
                .await
                .map_err(|_| "web_http_failed")?
                .map_err(|_| "web_http_failed")?;
        }
        Ok::<_, &str>(())
    })
    .await
    .map_err(|_| "web_shutdown_deadline")?;
    joined?;
    outcome?;
    Ok(())
}
