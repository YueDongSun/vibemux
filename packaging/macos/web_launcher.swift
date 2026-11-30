// The Finder launcher owns one web child. The project daemon has its own lifecycle.
import AppKit
import CryptoKit
import Foundation
import Security

struct LaunchError: LocalizedError {
    let message: String
    init(_ message: String) { self.message = message }
    var errorDescription: String? { message }
}

func approve(_ title: String, _ detail: String, _ action: String) -> Bool {
    let alert = NSAlert()
    alert.messageText = title
    alert.informativeText = detail
    alert.addButton(withTitle: action)
    alert.addButton(withTitle: "Cancel")
    return alert.runModal() == .alertFirstButtonReturn
}

func projectFolder() -> URL? {
    let env = ProcessInfo.processInfo.environment
    if let path = env["VIBEMUX_PROJECT"] ?? env["VIBEMUX_WORKSPACE"], !path.isEmpty {
        return URL(fileURLWithPath: path).standardizedFileURL.resolvingSymlinksInPath()
    }
    let panel = NSOpenPanel()
    panel.canChooseDirectories = true
    panel.canChooseFiles = false
    panel.allowsMultipleSelection = false
    panel.prompt = "Open WebUI"
    return panel.runModal() == .OK ? panel.url?.standardizedFileURL.resolvingSymlinksInPath() : nil
}

func tokenFile(for root: URL) throws -> URL {
    let support = try FileManager.default.url(for: .applicationSupportDirectory,
        in: .userDomainMask, appropriateFor: nil, create: true)
    let dir = support.appendingPathComponent("VibeMux WebUI/Tokens", isDirectory: true)
    guard dir.resolvingSymlinksInPath().path == dir.path else {
        throw LaunchError("The private token directory is a symbolic link.")
    }
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true,
        attributes: [.posixPermissions: 0o700])
    let attrs = try FileManager.default.attributesOfItem(atPath: dir.path)
    guard (attrs[.ownerAccountID] as? NSNumber)?.uint32Value == getuid(),
          let mode = attrs[.posixPermissions] as? NSNumber, mode.intValue & 0o077 == 0 else {
        throw LaunchError("The token directory must belong to you and have mode 0700.")
    }
    let key = SHA256.hash(data: Data(root.path.utf8)).map { String(format: "%02x", $0) }.joined()
    return dir.appendingPathComponent(key)
}

func privateToken(at url: URL) throws -> String {
    let descriptor = open(url.path, O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW, 0o600)
    if descriptor >= 0 {
        let file = FileHandle(fileDescriptor: descriptor, closeOnDealloc: true)
        var bytes = [UInt8](repeating: 0, count: 32)
        do {
            guard SecRandomCopyBytes(kSecRandomDefault, bytes.count, &bytes) == errSecSuccess else {
                throw LaunchError("Could not generate a private token.")
            }
            let token = Data(bytes).base64EncodedString()
                .replacingOccurrences(of: "+", with: "-").replacingOccurrences(of: "/", with: "_")
                .replacingOccurrences(of: "=", with: "")
            try file.write(contentsOf: Data(token.utf8))
            try file.synchronize()
            return token
        } catch {
            unlink(url.path)
            throw error
        }
    }
    guard errno == EEXIST else { throw LaunchError("Could not create the private token file.") }
    let fd = open(url.path, O_RDONLY | O_NOFOLLOW | O_NONBLOCK)
    guard fd >= 0 else { throw LaunchError("Could not open the private token.") }
    let file = FileHandle(fileDescriptor: fd, closeOnDealloc: true)
    var info = stat()
    guard fstat(fd, &info) == 0, info.st_mode & S_IFMT == S_IFREG, info.st_uid == getuid(),
          info.st_mode & 0o077 == 0, info.st_nlink == 1, info.st_size == 43,
          let data = try file.read(upToCount: 44), data.count == 43,
          let token = String(data: data, encoding: .ascii),
          token.range(of: "^[A-Za-z0-9_-]{43}$", options: .regularExpression) != nil else {
        throw LaunchError("The private token has invalid permissions or contents.")
    }
    return token
}

func webEnvironment(_ root: URL) throws -> [String: String]? {
    let fm = FileManager.default
    guard try root.resourceValues(forKeys: [.isDirectoryKey]).isDirectory == true else {
        throw LaunchError("Choose an existing project folder.")
    }
    var env = ProcessInfo.processInfo.environment
    let dir = root.appendingPathComponent(".vibemux", isDirectory: true)
    let config = dir.appendingPathComponent("web_config.json")
    guard config.resolvingSymlinksInPath().path == config.path else {
        throw LaunchError("Project web settings must be regular files inside the selected folder.")
    }
    if !fm.fileExists(atPath: config.path) {
        guard approve("Enable the local WebUI for this project?",
            "The board and data will be available to requests from this Mac on loopback. A random private instance token protects other requests. This starts the project daemon.",
            "Enable Local WebUI") else { return nil }
        let secret = try tokenFile(for: root)
        _ = try privateToken(at: secret)
        try fm.createDirectory(at: dir, withIntermediateDirectories: true,
            attributes: [.posixPermissions: 0o700])
        let settings: [String: Any] = ["schema_version": 1, "bind_address": "127.0.0.1:8420",
            "instance_token": ["secret_file": secret.path], "local_page_without_token": true,
            "enrollment_url": "https://operator.example/", "push_allowed_hosts": ["fcm.googleapis.com"],
            "vapid_subject": "mailto:local@example.invalid"]
        try JSONSerialization.data(withJSONObject: settings).write(to: config, options: .withoutOverwriting)
    } else {
        let attrs = try fm.attributesOfItem(atPath: config.path)
        guard attrs[.type] as? FileAttributeType == .typeRegular,
              let size = attrs[.size] as? NSNumber, size.intValue <= 32768,
              let settings = try JSONSerialization.jsonObject(with: Data(contentsOf: config)) as? [String: Any]
        else { throw LaunchError("The project web settings are invalid.") }
        // Only the legacy launcher's explicit variable can use the local replacement.
        // Keep any caller-supplied credential and every other secret reference intact.
        let reference = settings["instance_token"] as? [String: String]
        if reference == ["env_var": "VIBEMUX_WEB_TOKEN"], env["VIBEMUX_WEB_TOKEN"] == nil {
            let secret = try tokenFile(for: root)
            if !fm.fileExists(atPath: secret.path) &&
                !approve("Use a private token for this project?",
                    "The configured VIBEMUX_WEB_TOKEN is absent. Replacing the previous token signs out enrolled devices. To keep it, cancel and supply the configured variable.",
                    "Use Private Token") { return nil }
            env["VIBEMUX_WEB_TOKEN"] = try privateToken(at: secret)
        }
    }
    return env
}

final class Launcher: NSObject, NSApplicationDelegate {
    var child: Process?
    var project: URL?
    var board: URL?
    var closing = false
    var buffered = Data()

    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.activate(ignoringOtherApps: true)
        do {
            guard let root = projectFolder(), let env = try webEnvironment(root) else {
                NSApp.terminate(nil)
                return
            }
            guard let bin = Bundle.main.executableURL?.deletingLastPathComponent() else {
                throw LaunchError("Could not locate the bundled programs.")
            }
            project = root
            let process = Process()
            let pipe = Pipe()
            process.executableURL = bin.appendingPathComponent("vibemux_web")
            process.arguments = [root.path]
            process.environment = env
            process.standardError = pipe
            pipe.fileHandleForReading.readabilityHandler = { handle in
                let data = handle.availableData
                if data.isEmpty { handle.readabilityHandler = nil; return }
                DispatchQueue.main.async { self.receive(data) }
            }
            process.terminationHandler = { process in
                DispatchQueue.main.async {
                    self.child = nil
                    if self.closing { NSApp.reply(toApplicationShouldTerminate: true); return }
                    if process.terminationStatus != 0 || self.board == nil {
                        self.alert("The web service could not run. Check the configured credential, project lease and loopback port.")
                    }
                    NSApp.terminate(nil)
                }
            }
            try process.run()
            child = process
        } catch {
            alert(error.localizedDescription)
            NSApp.terminate(nil)
        }
    }

    func receive(_ data: Data) {
        guard board == nil else { return }
        buffered.append(data)
        while let end = buffered.firstIndex(of: 10) {
            let line = String(decoding: buffered[..<end], as: UTF8.self)
            buffered.removeSubrange(...end)
            let fields = line.split(separator: " ")
            guard fields.count == 3, fields[0] == "web_listening",
                  fields[1].hasPrefix("address="),
                  let url = URL(string: "http://" + fields[1].dropFirst(8) + "/"),
                  url.port != nil, url.user == nil, url.password == nil,
                  let host = url.host else { continue }
            var ipv4 = in_addr()
            let loopbackV4 = inet_pton(AF_INET, host, &ipv4) == 1 &&
                UInt32(bigEndian: ipv4.s_addr) >> 24 == 127
            guard loopbackV4 || host == "::1" || host == "[::1]" else { continue }
            // This address comes from the child's successfully bound, validated loopback listener.
            do {
                guard let root = project, let bin = Bundle.main.executableURL?.deletingLastPathComponent()
                else { throw LaunchError("Could not locate the project daemon.") }
                func daemon(_ action: String) throws -> Bool {
                    let process = Process()
                    process.executableURL = bin.appendingPathComponent("vibemuxctl")
                    process.arguments = ["daemon", action, "--project-root", root.path]
                    process.standardOutput = FileHandle.nullDevice
                    process.standardError = FileHandle.nullDevice
                    try process.run()
                    process.waitUntilExit()
                    return process.terminationStatus == 0
                }
                guard try daemon("health") || daemon("start") else {
                    throw LaunchError("The project daemon could not start. Check daemon health for this folder.")
                }
            } catch {
                alert(error.localizedDescription)
                NSApp.terminate(nil)
                return
            }
            board = url
            NSWorkspace.shared.open(url)
            return
        }
        if buffered.count > 4096 { buffered.removeAll() }
    }

    func alert(_ message: String) {
        let box = NSAlert()
        box.messageText = "VibeMux WebUI"
        box.informativeText = message
        box.runModal()
    }

    func applicationShouldHandleReopen(_ app: NSApplication, hasVisibleWindows: Bool) -> Bool {
        if let url = board { NSWorkspace.shared.open(url) }
        return true
    }

    func applicationShouldTerminate(_ app: NSApplication) -> NSApplication.TerminateReply {
        guard let process = child, process.isRunning else { return .terminateNow }
        closing = true
        process.interrupt()
        return .terminateLater
    }
}

umask(0o077)
let app = NSApplication.shared
let delegate = Launcher()
app.delegate = delegate
app.setActivationPolicy(.regular)
let menu = NSMenu()
let appItem = NSMenuItem()
let appMenu = NSMenu()
appMenu.addItem(withTitle: "Quit VibeMux WebUI", action: #selector(NSApplication.terminate(_:)),
                keyEquivalent: "q")
appItem.submenu = appMenu
menu.addItem(appItem)
app.mainMenu = menu
app.run()
