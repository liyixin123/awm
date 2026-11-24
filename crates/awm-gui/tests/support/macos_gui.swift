import ApplicationServices
import Foundation

struct TestFailure: LocalizedError {
    let message: String
    var errorDescription: String? { message }
}

func attribute<T>(_ element: AXUIElement, _ name: String) -> T? {
    var value: CFTypeRef?
    guard AXUIElementCopyAttributeValue(element, name as CFString, &value) == .success else {
        return nil
    }
    return value as? T
}

func findElement(in app: AXUIElement, identifier: String) -> AXUIElement? {
    var pending: [AXUIElement] = attribute(app, kAXWindowsAttribute) ?? []
    while let element = pending.popLast() {
        let current: String? = attribute(element, kAXIdentifierAttribute)
        if current == identifier {
            return element
        }
        let children: [AXUIElement] = attribute(element, kAXChildrenAttribute) ?? []
        pending.append(contentsOf: children)
    }
    return nil
}

func hasLabel(_ element: AXUIElement, _ expected: String) -> Bool {
    [kAXTitleAttribute, kAXDescriptionAttribute, kAXValueAttribute].contains { name in
        let label: String? = attribute(element, name)
        return label == expected
    }
}

func waitForElement(
    in app: AXUIElement, process: Process, identifier: String, label: String
) throws -> AXUIElement {
    let deadline = ProcessInfo.processInfo.systemUptime + 15
    repeat {
        guard process.isRunning else {
            throw TestFailure(message: "awm-gui exited while waiting for \(identifier)")
        }
        if let element = findElement(in: app, identifier: identifier), hasLabel(element, label) {
            return element
        }
        Thread.sleep(forTimeInterval: 0.1)
    } while ProcessInfo.processInfo.systemUptime < deadline
    throw TestFailure(message: "Timed out waiting for \(identifier) with label ‘\(label)’")
}

func run() throws {
    guard CommandLine.arguments.count == 4 else {
        throw TestFailure(message: "Expected the awm-gui executable, task row ID, and task title")
    }
    guard AXIsProcessTrusted() else {
        throw TestFailure(message: "Enable Accessibility for the terminal running this test in System Settings and retry")
    }

    let process = Process()
    process.executableURL = URL(fileURLWithPath: CommandLine.arguments[1])
    process.standardOutput = FileHandle.standardError
    process.standardError = FileHandle.standardError
    try process.run()
    defer {
        if process.isRunning { process.terminate() }
        process.waitUntilExit()
    }

    let app = AXUIElementCreateApplication(process.processIdentifier)
    AXUIElementSetMessagingTimeout(app, 1)
    let row = try waitForElement(
        in: app, process: process, identifier: CommandLine.arguments[2], label: CommandLine.arguments[3])
    let detail = "task-detail-title"
    guard findElement(in: app, identifier: detail) == nil else {
        throw TestFailure(message: "Task details appeared before the task was selected")
    }

    let result = AXUIElementPerformAction(row, kAXPressAction as CFString)
    guard result == .success else {
        throw TestFailure(message: "Could not press the task row (AXError \(result.rawValue))")
    }
    _ = try waitForElement(
        in: app, process: process, identifier: detail, label: CommandLine.arguments[3])
}

do {
    try run()
} catch {
    FileHandle.standardError.write(Data("\(error.localizedDescription)\n".utf8))
    exit(EXIT_FAILURE)
}
