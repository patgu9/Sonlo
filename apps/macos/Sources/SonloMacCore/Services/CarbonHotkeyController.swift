import Carbon.HIToolbox
import AppKit
import ApplicationServices

public protocol ModifierMonitoringPermissionProviding: Sendable {
    @MainActor func isAuthorized() -> Bool
    @MainActor func openSystemSettings()
}

public struct SystemModifierMonitoringPermissionProvider: ModifierMonitoringPermissionProviding {
    public init() {}
    @MainActor public func isAuthorized() -> Bool {
        AXIsProcessTrusted() || CGPreflightListenEventAccess()
    }

    @MainActor public func openSystemSettings() {
        if let url = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility") {
            NSWorkspace.shared.open(url)
        }
    }
}

public protocol HotkeyControlling: AnyObject, Sendable {
    @MainActor func register(
        binding: HotkeyBinding,
        onPressed: @escaping @MainActor () -> Void,
        onReleased: @escaping @MainActor () -> Void
    ) -> HotkeyRegistrationResult
    @MainActor func unregister()
}

typealias FnFlagsHandler = @MainActor (UInt32, NSEvent.ModifierFlags) -> Void

@MainActor
protocol FnMonitorProviding: AnyObject, Sendable {
    func addGlobal(_ handler: @escaping FnFlagsHandler) -> UUID?
    func addLocal(_ handler: @escaping FnFlagsHandler) -> UUID?
    func remove(_ id: UUID)
    func isFnDown() -> Bool
}

@MainActor
private final class AppKitFnMonitors: FnMonitorProviding {
    private var tokens: [UUID: Any] = [:]

    nonisolated init() {}

    func addGlobal(_ handler: @escaping FnFlagsHandler) -> UUID? {
        store(NSEvent.addGlobalMonitorForEvents(matching: .flagsChanged) { event in
            MainActor.assumeIsolated { handler(UInt32(event.keyCode), event.modifierFlags) }
        })
    }

    func addLocal(_ handler: @escaping FnFlagsHandler) -> UUID? {
        store(NSEvent.addLocalMonitorForEvents(matching: .flagsChanged) { event in
            MainActor.assumeIsolated { handler(UInt32(event.keyCode), event.modifierFlags) }
            return event
        })
    }

    private func store(_ token: Any?) -> UUID? {
        guard let token else { return nil }
        let id = UUID()
        tokens[id] = token
        return id
    }

    func remove(_ id: UUID) {
        if let token = tokens.removeValue(forKey: id) { NSEvent.removeMonitor(token) }
    }

    func isFnDown() -> Bool { NSEvent.modifierFlags.contains(.function) }
}

private enum FnPressState {
    case waitingForRelease, idle, pressed
}

private final class CarbonHotkeyCallbackBox {
    var hotKeyID: UInt32
    var onPressed: @MainActor () -> Void
    var onReleased: @MainActor () -> Void

    init(
        hotKeyID: UInt32,
        onPressed: @escaping @MainActor () -> Void,
        onReleased: @escaping @MainActor () -> Void
    ) {
        self.hotKeyID = hotKeyID
        self.onPressed = onPressed
        self.onReleased = onReleased
    }
}

private let sonloHotKeySignature: OSType = 0x534E_4C4F // 'SNLO'

private let carbonHotKeyEventHandler: EventHandlerUPP = { _, eventRef, userData in
    guard let eventRef, let userData else {
        return OSStatus(eventNotHandledErr)
    }
    var hotKeyID = EventHotKeyID()
    let status = GetEventParameter(
        eventRef,
        EventParamName(kEventParamDirectObject),
        EventParamType(typeEventHotKeyID),
        nil,
        MemoryLayout<EventHotKeyID>.size,
        nil,
        &hotKeyID
    )
    guard status == noErr, hotKeyID.signature == sonloHotKeySignature else {
        return OSStatus(eventNotHandledErr)
    }

    let box = Unmanaged<CarbonHotkeyCallbackBox>.fromOpaque(userData).takeUnretainedValue()
    guard hotKeyID.id == box.hotKeyID else {
        return OSStatus(eventNotHandledErr)
    }

    let kind = GetEventKind(eventRef)
    if kind == UInt32(kEventHotKeyPressed) {
        let callback = box.onPressed
        DispatchQueue.main.async {
            callback()
        }
        return noErr
    } else if kind == UInt32(kEventHotKeyReleased) {
        let callback = box.onReleased
        DispatchQueue.main.async {
            callback()
        }
        return noErr
    }

    return OSStatus(eventNotHandledErr)
}

public final class CarbonHotkeyController: HotkeyControlling, @unchecked Sendable {
    @MainActor private var eventHandlerRef: EventHandlerRef?
    @MainActor private var hotKeyRef: EventHotKeyRef?
    @MainActor private var callbackBox: CarbonHotkeyCallbackBox?
    @MainActor private var nextHotKeyID: UInt32 = 1

    @MainActor private var fnRegistration: (id: UUID, global: UUID, local: UUID)?
    @MainActor private var fnState = FnPressState.idle
    @MainActor private var fnPressed: (@MainActor () -> Void)?
    @MainActor private var fnReleased: (@MainActor () -> Void)?
    private let modifierPermissionProvider: any ModifierMonitoringPermissionProviding

    private let monitors: any FnMonitorProviding

    init(modifierPermissionProvider: any ModifierMonitoringPermissionProviding, monitors: any FnMonitorProviding) {
        self.modifierPermissionProvider = modifierPermissionProvider
        self.monitors = monitors
    }

    public init(
        modifierPermissionProvider: any ModifierMonitoringPermissionProviding = SystemModifierMonitoringPermissionProvider()
    ) {
        self.modifierPermissionProvider = modifierPermissionProvider
        self.monitors = AppKitFnMonitors()
    }

    @MainActor
    func handleFnFlagsChanged(keyCode: UInt32, modifierFlags: NSEvent.ModifierFlags) {
        switch fnState {
        case .waitingForRelease:
            if !modifierFlags.contains(.function) { fnState = .idle }
        case .pressed:
            guard !modifierFlags.contains(.function) else { return }
            fnState = .idle
            fnReleased?()
        case .idle:
            guard keyCode == UInt32(kVK_Function), modifierFlags.contains(.function),
                  HotkeyBinding.carbonModifiers(from: modifierFlags) == 0, let fnPressed else { return }
            guard modifierPermissionProvider.isAuthorized() else {
                fnState = .waitingForRelease
                return
            }
            fnState = .pressed
            fnPressed()
        }
    }

    deinit {
        if let registration = fnRegistration {
            Task { @MainActor [monitors] in
                monitors.remove(registration.global)
                monitors.remove(registration.local)
            }
        }
        let handler = eventHandlerRef
        let keyRef = hotKeyRef
        if let keyRef {
            UnregisterEventHotKey(keyRef)
        }
        if let handler {
            RemoveEventHandler(handler)
        }
    }

    @MainActor
    public func register(
        binding: HotkeyBinding,
        onPressed: @escaping @MainActor () -> Void,
        onReleased: @escaping @MainActor () -> Void
    ) -> HotkeyRegistrationResult {
        unregister()

        if binding.isFnKey {
            guard modifierPermissionProvider.isAuthorized() else { return .permissionRequired }
            let id = UUID()
            let handler: FnFlagsHandler = { [weak self] code, flags in
                guard let self, self.fnRegistration?.id == id else { return }
                self.handleFnFlagsChanged(keyCode: code, modifierFlags: flags)
            }
            let global = monitors.addGlobal(handler)
            let local = monitors.addLocal(handler)
            let authorized = modifierPermissionProvider.isAuthorized()
            guard authorized, let global, let local else {
                if let global { monitors.remove(global) }
                if let local { monitors.remove(local) }
                return authorized ? .failed(osStatus: Int32(eventNotHandledErr)) : .permissionRequired
            }
            fnState = monitors.isFnDown() ? .waitingForRelease : .idle
            fnPressed = onPressed
            fnReleased = onReleased
            fnRegistration = (id, global, local)
            return .registered
        }

        let currentID = nextHotKeyID
        nextHotKeyID &+= 1
        if nextHotKeyID == 0 {
            nextHotKeyID = 1
        }

        let box = CarbonHotkeyCallbackBox(
            hotKeyID: currentID,
            onPressed: onPressed,
            onReleased: onReleased
        )
        self.callbackBox = box

        var eventTypes = [
            EventTypeSpec(
                eventClass: OSType(kEventClassKeyboard),
                eventKind: UInt32(kEventHotKeyPressed)
            ),
            EventTypeSpec(
                eventClass: OSType(kEventClassKeyboard),
                eventKind: UInt32(kEventHotKeyReleased)
            ),
        ]

        var installedHandler: EventHandlerRef?
        let installStatus = InstallEventHandler(
            GetApplicationEventTarget(),
            carbonHotKeyEventHandler,
            eventTypes.count,
            &eventTypes,
            Unmanaged.passUnretained(box).toOpaque(),
            &installedHandler
        )
        guard installStatus == noErr, let installedHandler else {
            self.callbackBox = nil
            return .failed(osStatus: installStatus)
        }

        let carbonHotKeyID = EventHotKeyID(signature: sonloHotKeySignature, id: currentID)
        var registeredRef: EventHotKeyRef?
        let registerStatus = RegisterEventHotKey(
            binding.keyCode,
            binding.carbonModifiers,
            carbonHotKeyID,
            GetApplicationEventTarget(),
            0,
            &registeredRef
        )
        guard registerStatus == noErr, let registeredRef else {
            RemoveEventHandler(installedHandler)
            self.callbackBox = nil
            return .failed(osStatus: registerStatus)
        }

        self.eventHandlerRef = installedHandler
        self.hotKeyRef = registeredRef
        return .registered
    }

    @MainActor
    public func unregister() {
        let registration = fnRegistration
        fnRegistration = nil
        fnState = .idle
        fnPressed = nil
        fnReleased = nil
        if let registration {
            monitors.remove(registration.global)
            monitors.remove(registration.local)
        }
        if let hotKeyRef {
            UnregisterEventHotKey(hotKeyRef)
            self.hotKeyRef = nil
        }
        if let eventHandlerRef {
            RemoveEventHandler(eventHandlerRef)
            self.eventHandlerRef = nil
        }
        self.callbackBox = nil
    }
}

public enum HotkeyRegistrationResult: Equatable, Sendable {
    case registered
    case permissionRequired
    case failed(osStatus: Int32)
}
