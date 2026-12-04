// The stall scene, Swift port — guests/rust/stall.rs,
// tools/scenes/stall.steps.

import Foundation
import Kaya

// Past the watchdog's one-second threshold.
let blockSeconds = 2.5

// A day, never a literal park (docs/traps.md, the stall scene wedges for a DAY).
let wedgeSeconds = 86400.0

KayaApp.run { app in
    app.build { tx in
        tx.window(title: "stall")
        let status = tx.signal(.str("ready"))
        let arrived = tx.signal(.bool(false))
        let root = tx.column { root in
            tx.setA11yId(tx.label(bind: status), "status")  // label#0

            // DELIBERATELY WRONG, and the only place in this repo that is.
            tx.button(
                "block",
                onClick: { inner in  // button#0
                    Thread.sleep(forTimeInterval: blockSeconds)
                })
            tx.button(
                "ping",
                onClick: { inner in  // button#1
                    inner.write(status, .str("pinged"))
                })
            tx.button(
                "wedge",
                onClick: { inner in  // button#2
                    Thread.sleep(forTimeInterval: wedgeSeconds)
                })
            tx.button(
                "late",
                onClick: { inner in  // button#3
                    Thread.sleep(forTimeInterval: blockSeconds)
                    inner.write(arrived, .bool(true))
                })
            _ = tx.when(arrived) { t in t.setA11yId(t.button("arrived"), "arrived") }
            return root
        }
        tx.mount(root)
    }
}
