import CoreGraphics
import XCTest
import DuneUI

/// The boot screen's eyes are placed by arithmetic, so the arithmetic is what is tested here: the
/// Python guards (`Tests/test_boot_blink.py`) check that the fractions are the artwork's, and these
/// check that a fraction of the artwork is a fraction of what is on screen — including on the phone,
/// where the splash is cropped to fill rather than letterboxed.
final class BootScreenGeometryTests: XCTestCase {

    private let lockup = CGSize(width: 1600, height: 460)
    private let splash = CGSize(width: 1290, height: 2796)

    func test_the_lockup_fits_whole_and_centred() throws {
        // 280 pt wide in a tall window: 1600 x 460 scales by 0.175 to 280 x 80.5, centred vertically.
        let rect = BootScreen.artworkRect(lockup, in: CGSize(width: 280, height: 600), mode: .fit)
        XCTAssertEqual(rect.minX, 0, accuracy: 0.001)
        XCTAssertEqual(rect.width, 280, accuracy: 0.001)
        XCTAssertEqual(rect.height, 80.5, accuracy: 0.001)
        XCTAssertEqual(rect.minY, (600 - 80.5) / 2, accuracy: 0.001)
    }

    func test_the_splash_fills_the_screen_and_overhangs_the_crop() throws {
        // A 390 x 844 phone: the splash scales by 0.302326 (width-limited) to 390 x 845.3, so it
        // overhangs the top and bottom by about 0.65 pt each and never letterboxes.
        let rect = BootScreen.artworkRect(splash, in: CGSize(width: 390, height: 844), mode: .fill)
        XCTAssertEqual(rect.width, 390, accuracy: 0.01)
        XCTAssertEqual(rect.height, 2796 * (390.0 / 1290.0), accuracy: 0.01)
        XCTAssertGreaterThan(rect.height, 844)
        XCTAssertLessThan(rect.minY, 0)
        XCTAssertEqual(rect.midX, 195, accuracy: 0.01)
    }

    func test_a_zero_box_is_zero_rather_than_a_division_by_zero() throws {
        XCTAssertEqual(BootScreen.artworkRect(splash, in: .zero, mode: .fill), .zero)
        XCTAssertEqual(BootScreen.artworkRect(.zero, in: CGSize(width: 390, height: 844), mode: .fill),
                       .zero)
    }

    func test_the_eyes_are_inside_the_artwork() throws {
        for (artwork, eyes) in [(lockup, BootScreen.lockupEyes), (splash, BootScreen.splashEyes)] {
            XCTAssertEqual(eyes.count, 2, "the mark has two eyes")
            for eye in eyes {
                XCTAssertGreaterThan(eye.centre.x - eye.radii.width, 0)
                XCTAssertLessThan(eye.centre.x + eye.radii.width, 1)
                XCTAssertGreaterThan(eye.centre.y - eye.radii.height, 0)
                XCTAssertLessThan(eye.centre.y + eye.radii.height, 1)
            }
            // `artwork` is only here so a mis-sized pair is caught by the bounds above.
            XCTAssertGreaterThan(artwork.width, 0)
        }
    }

    func test_a_blink_is_between_a_tenth_and_a_sixth_of_a_second() throws {
        let one = BootScreen.lidCloseDuration + BootScreen.lidOpenDuration
        let second = BootScreen.doubleBlinkCloseDuration + BootScreen.doubleBlinkOpenDuration
        for blink in [one, second] {
            XCTAssertGreaterThanOrEqual(blink, 0.100)
            XCTAssertLessThanOrEqual(blink, 0.160)
        }
        XCTAssertGreaterThan(BootScreen.blinkInterval.lowerBound, 2.5)
        XCTAssertGreaterThan(BootScreen.blinkInterval.upperBound,
                             BootScreen.blinkInterval.lowerBound)
    }
}
