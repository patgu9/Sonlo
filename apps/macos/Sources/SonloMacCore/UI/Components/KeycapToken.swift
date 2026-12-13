import Foundation

struct KeycapToken: Identifiable, Equatable {
    let id: String
    let symbol: String
    let isLast: Bool

    static func tokens(from symbols: [String]) -> [KeycapToken] {
        let count = symbols.count
        return symbols.enumerated().map { index, symbol in
            KeycapToken(
                id: "\(symbol)-\(index)",
                symbol: symbol,
                isLast: index == count - 1
            )
        }
    }
}
