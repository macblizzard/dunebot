import Foundation
#if os(macOS) && canImport(SystemConfiguration)
import SystemConfiguration
#endif
#if canImport(UIKit)
import UIKit
#endif

/// This device's display name.
///
/// `ProcessInfo.hostName` and `Host.current()` both resolve the hostname through Bonjour/mDNS on
/// macOS, which raises the Local Network permission prompt on first read. This helper reads the
/// locally stored computer name instead, so naming a device in a reaction or device list never
/// triggers discovery permission.
public enum DeviceName {
    public static func local() -> String {
        #if os(macOS) && canImport(SystemConfiguration)
        if let name = SCDynamicStoreCopyComputerName(nil, nil) as String?, !name.isEmpty {
            return name
        }
        #endif
        #if canImport(UIKit)
        let device = UIDevice.current.name
        if !device.isEmpty { return device }
        #endif
        if let env = ProcessInfo.processInfo.environment["HOSTNAME"], !env.isEmpty {
            return env
        }
        return "This device"
    }
}
