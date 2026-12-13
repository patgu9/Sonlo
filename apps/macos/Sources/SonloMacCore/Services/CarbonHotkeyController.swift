import Carbon.HIToolbox
import AppKit

public protocol ModifierMonitoringPermissionProviding: Sendable {
    func isAuthorized() -> Bool
    @MainActor func openSystemSettings()
}

public struct SystemModifierMonitoringPermissionProvider: ModifierMonitoringPermissionProviding {
    public init() {}
    public func isAuthorized() -> Bool { false }
    @MainActor public func openSystemSettings() {}
}

public protocol HotkeyControlling: AnyObject, Sendable {
    @MainActor func register(
        binding: HotkeyBinding,
        onPressed: @escaping @MainActor () -> Void,
        onReleased: @escaping @MainActor () -> Void
    ) -> HotkeyRegistrationResult
    @MainActor func unregister()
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

    private let modifierPermissionProvider: any ModifierMonitoringPermissionProviding

    public init(
        modifierPermissionProvider: any ModifierMonitoringPermissionProviding = SystemModifierMonitoringPermissionProvider()
    ) {
        self.modifierPermissionProvider = modifierPermissionProvider
    }

    @MainActor
    func handleFnFlagsChanged(keyCode: UInt32, modifierFlags: NSEvent.ModifierFlags) {}

    deinit {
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
