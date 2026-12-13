import Foundation
import Observation

@MainActor
@Observable
public final class SettingsTransientState: CustomDebugStringConvertible {
    public var draftAPIKey: String = ""

    public init() {}

    public func clearSensitiveDraft() {
        draftAPIKey = ""
    }

    public nonisolated var debugDescription: String {
        "SettingsTransientState(draftAPIKey: <redacted>)"
    }
}
