import SwiftUI
import UIKit
import XCTest
@testable import Loft
@testable import LoftKit

/// On the iPhone, a state's text takes its darker ink in light mode and keeps the bright colour in dark mode (#943).
final class ThemeInkTests: XCTestCase {
    private func hex(_ color: Color, _ style: UIUserInterfaceStyle) -> String {
        let c = UIColor(color).resolvedColor(with: UITraitCollection(userInterfaceStyle: style))
        var r: CGFloat = 0, g: CGFloat = 0, b: CGFloat = 0, a: CGFloat = 0
        c.getRed(&r, green: &g, blue: &b, alpha: &a)
        return String(format: "%02X%02X%02X", Int((r * 255).rounded()), Int((g * 255).rounded()), Int((b * 255).rounded()))
    }

    func testStatesTakeTheirInkInLightModeAndTheBrightColourInDark() {
        let inks = [(AgentState.working, "1A7563"), (.waitingApproval, "995C00"), (.failed, "C22E29")]
        for (state, light) in inks {
            XCTAssertEqual(hex(state.ink, .light), light, "\(state)")
            XCTAssertEqual(hex(state.ink, .dark), hex(state.color, .dark), "\(state)")
        }
        XCTAssertEqual(hex(TaskState.blocked.ink, .light), "995C00")
        XCTAssertEqual(hex(TaskState.inProgress.ink, .light), "1A7563")
        // Done is the web's good mint, not the accent (#945).
        XCTAssertEqual(hex(TaskState.done.ink, .light), "1A7563")
        XCTAssertEqual(hex(TaskState.done.ink, .dark), "5FD4B8")
        XCTAssertEqual(hex(TaskState.done.color, .dark), "5FD4B8")
    }
}
