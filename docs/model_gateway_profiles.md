# Explicit AAG model-peer profiles

`vibemux_model_peer` accepts a secret-free gateway profile in its existing stdin
bootstrap. It supports nonstreaming Anthropic Messages, OpenAI Chat Completions,
OpenAI Responses, and Gemini GenerateContent through an explicitly chosen local
AAG listener. A profile is an operator-owned JSON document, not a new desktop
settings registry. The legacy CC Switch inventory and selection path remains
available and read-only.

## Profile and bootstrap

The process reads one JSON line of at most 16 KiB. For example, save the following
as one line in a private bootstrap file outside version control:

```json
{"mode":"probe","gateway_profile":{"schema_version":1,"label":"AAG Messages","endpoint":"http://127.0.0.1:8989","model":"precise:example-model","protocol":"anthropic_messages","credential_env":"AAG_GATEWAY_TOKEN","anthropic_auth":"x_api_key"},"max_output_tokens":1024}
```

Replace the endpoint with the actual local AAG listener and the model with an
exact selector advertised by that gateway. Explicit profiles preserve the model
literally; they do not strip context suffixes or substitute another model.
The invoking process must supply the named environment variable. The token must
not appear in this JSON, command-line arguments, logs, or repository files.
It is resolved only when loading the selected provider.

| `protocol` | Request target | Authentication |
| --- | --- | --- |
| `anthropic_messages` | `/v1/messages` | `x-api-key`; optional `anthropic_auth: "bearer"` |
| `openai_chat_completions` | `/v1/chat/completions` | Bearer |
| `openai_responses` | `/v1/responses` | Bearer |
| `gemini_generate_content` | `/v1beta/models/<encoded-model>:generateContent` | `x-goog-api-key` |

`anthropic_auth` defaults to `x_api_key` and is rejected on other protocols.
Gemini uses the model as one percent-encoded path segment and never puts a key in
the URL. Its generation configuration carries only `maxOutputTokens`; the native
single-candidate default avoids adding unsupported projection options.

The profile schema is version 1 and rejects unknown fields, including inline key
fields. Endpoints must be plain HTTP loopback origins without credentials, query,
fragment or an API path. Numeric loopback addresses are accepted; `localhost` is
pinned to `127.0.0.1` rather than resolved through ambient DNS. Environment names
use ASCII identifier syntax and are bounded to 128 bytes. Models are bounded to
256 bytes and cannot contain whitespace/control characters. Labels are bounded
to 128 bytes and cannot contain control characters.

The gateway profile and either legacy source field are mutually exclusive. This
older bootstrap still selects the same read-only CC Switch provider:

```json
{"mode":"probe","cc_switch_database":"<absolute-private-database-path>","selection":{"app_type":"claude","provider_id":"<selected-id>"}}
```

Legacy profiles retain their existing supported interfaces and Claude `[1M]`
annotation handling. They are not reinterpreted as gateway profiles. The canonical Supervisor supports separately configured, receipt-bound AAG roles. See the [Supervisor protocol](a2a_supervisor_protocol.md). Ordinary `gateway_profile` is intended for standalone model-peer use.

## Probe and serve

`mode: "probe"` sends the existing fixed JSON-only request for `{"ok":true}`.
The optional top-level `max_output_tokens` must be between 1 and 4096; omission
keeps the previous 1024-token behavior. A provider rejection still produces the
existing stdout receipt with `ok: false`; check the receipt, not only exit status.
Bootstrap/credential failures use the existing exit-4 stderr error envelope.
The probe output fields are unchanged, and contain no prompt, answer or key.
`configured_model` and `wire_model` describe requested selectors, not an attested
underlying provider or model weight.

`mode: "serve"` loads the same gateway profile into the real `ModelExecutor` and
accepts the existing `peer_id` and peer `bearer_token` bootstrap fields. The latter
is the separate local A2A peer credential, not the gateway token. Probe-only
`max_output_tokens` is rejected in serve mode; the existing executor uses its
2048-token request bound. EOF or an owner stop line performs owned shutdown.
`inventory` remains a legacy CC Switch operation and does not resolve profiles.

All requests retain the 90-second deadline, 24-KiB prompt bound, 256-KiB response
bound, no redirects, no ambient proxy and no automatic retries. Explicit gateway
responses require completed terminal state and the expected assistant/model
role. Truncated, refused, malformed or tool-call responses fail even if a text
fragment happens to parse as JSON. Responses reasoning/commentary and Gemini
thought parts are excluded. New-protocol text fragments concatenate without
inserted separators. Missing usage remains unknown; Gemini candidate tokens are
not inferred from total or thought token counts.

## Compatibility and security boundary

This is an additive profile-schema-1 extension to the pre-alpha model-peer
bootstrap. Old valid bootstraps and probe receipts remain compatible. Older
binaries reject the new profile field; there is no silent fallback to a vendor
configuration or CC Switch database. No canonical event, SQLite, A2A wire,
workflow configuration, or desktop settings schema changes.

The profile grants network use only to an operator-selected loopback listener
and resolves only its named credential. Debug output redacts profile identity,
paths/endpoints and credentials. External errors retain fixed codes; response
bodies are never added to diagnostics. The peer writes neither CC Switch nor
native vendor settings. This boundary trusts the selected local listener; it
does not attest that listener's upstream identity. Canonical live routes require separate bound-receipt admission.

## Verification

Focused commands (set `CARGO_TARGET_DIR` to an isolated build directory when
preserving an installed binary):

```text
cargo fmt -p vibemux_model_peer -- --check
cargo test --locked --offline -p vibemux_model_peer
cargo clippy --locked --offline -p vibemux_model_peer --all-targets -- -D warnings
cargo build --locked --offline -p vibemux_model_peer
```

The tests use owned loopback servers and synthetic child-process credentials.
They cover all four protocol shapes plus Anthropic bearer auth, encoded model
selectors, strict output extraction, missing credentials, conflicting sources,
legacy compatibility and serve startup/shutdown. They need permission to bind
local test listeners.

A separately authorized macOS operator run on 2026-11-10 exercised all five
auth/protocol variants against live AAG using `precise:glm-5.3-flash`. Five final
requests passed; an earlier Gemini request was rejected with HTTP 400 before
upstream work because `candidateCount` was unsupported, and only that case was
retried after removing the field. The five successful usage records reported
160 input and 227 output tokens in aggregate. Every request routed through the
same admitted Anthropic upstream; this proves five frontend interfaces, not
five vendor credentials. Windows/Linux execution, streaming, and live A2A
supervisor or canonical workflow acceptance remain unverified.
