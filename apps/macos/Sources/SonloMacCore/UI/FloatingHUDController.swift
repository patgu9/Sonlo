import AppKit
import Foundation

@MainActor
public final class FloatingHUDController: NSObject {
    public private(set) var panel: NSPanel?

    public init(model: AppModel) {
        _ = model
        super.init()
    }

    public func syncVisibility() {}
    public func hide() {}
}
