//! THE ONE GUEST THAT MISUSES KAYA ON PURPOSE (tools/scenes/stall.steps):
//! do not "fix" the sleeps onto a worker; `ping` makes the work PENDING.

pub(crate) fn app(ctx: kaya::AppCtx) {
    #[derive(Clone, Copy)]
    enum Msg {
        Block,
        Ping,
        Wedge,
        Late,
    }

    // Past the watchdog's one-second threshold, and no longer.
    const BLOCK: std::time::Duration = std::time::Duration::from_millis(2500);

    // A day, never a literal park (docs/traps.md, "The stall scene wedges
    // for a DAY").
    const WEDGE: std::time::Duration = std::time::Duration::from_secs(86_400);

    let msgs = kaya::Messages::<Msg>::new();
    let (status, arrived) = ctx.apply(|tx| {
        tx.window(kaya::DEFAULT_WINDOW).title("stall");
        let status = tx.signal("ready");
        let arrived = tx.signal(false);
        let root = tx
            .column(|tx| {
                tx.label(status); // label#0
                let block = tx.button("block").id(); // button#0
                msgs.on_click(block, Msg::Block);
                let ping = tx.button("ping").id(); // button#1
                msgs.on_click(ping, Msg::Ping);
                let wedge = tx.button("wedge").id(); // button#2
                msgs.on_click(wedge, Msg::Wedge);
                let late = tx.button("late").id(); // button#3
                msgs.on_click(late, Msg::Late);
                tx.when(arrived, |t| {
                    let button = t.button("arrived");
                    t.a11y_id(button, "arrived");
                });
            })
            .id();
        tx.mount(root);
        (status, arrived)
    });

    while let Some(msg) = msgs.next(&ctx) {
        match msg {
            // DELIBERATELY WRONG, and the only place in this repo that is.
            Msg::Block => std::thread::sleep(BLOCK),
            Msg::Ping => ctx.apply(|tx| tx.write(status, "pinged")),
            Msg::Wedge => std::thread::sleep(WEDGE),
            Msg::Late => {
                std::thread::sleep(BLOCK);
                ctx.apply(|tx| tx.write(arrived, true));
            }
        }
    }
}

fn main() {
    kaya::run(app)
}
