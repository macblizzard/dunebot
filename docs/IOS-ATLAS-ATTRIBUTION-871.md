# iOS debug 871: assistant reply attribution

Based on the existing 870 notification branch so the user's retained-card changes remain available. This patch changes only the shared legacy text parser, regression tests and debug documentation. No host deployment or macOS release.

Cause: BotMessageLabel.parse previously interpreted arbitrary ` → ` and later `: ` punctuation as an inter-bot envelope. An Atlas cleanup summary therefore became a fake sender label and lost its beginning inside a green BotMessageRow.

Fix: require exactly `Assistant` or `Assistant (<valid profile>)` before the legacy arrow, with a single-line target header. The explicit Message from/to robot stamps and structured TranscriptEntry.BotMessage mapping are preserved. No stored transcript rewriting is required: reopening/reloading the app reclassifies the original text.

Validation: XCTest regression fixtures cover the reported cleanup summary, generic arrows/colon prose, quoted and multiline fake headers, malformed profiles, the valid historical header, explicit current relay stamps and genuine structured incoming/outgoing exchanges. Full Swift test and archive results are recorded by the associated CI run.

Physical-device acceptance pending: reopen Atlas, inspect the prior cleanup answer, confirm its complete beginning and normal assistant bubble, then verify a genuine bot-to-bot exchange still shows the actual peer. The raw host entry was not available to this patch; if a row already has incorrect structured bot_message metadata, investigate that separately rather than discarding valid metadata.

No merge or release publication. The previous notification follow-up's outstanding issues are outside this attribution-only fix.
