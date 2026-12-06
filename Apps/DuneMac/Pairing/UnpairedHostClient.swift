import Foundation
import DuneKit

/// The client a Mac holds before a host is paired, and after a Disconnect.
///
/// Every answer comes from `HostClientProtocol`'s own defaults: reads that can return nothing
/// return nothing, and everything that would change a host refuses with its typed error. The
/// window never presents a host while this is installed, so the refusals are a guardrail for a
/// screen that raced the pairing, not a story the person reads.
struct UnpairedHostClient: HostClientProtocol {}
