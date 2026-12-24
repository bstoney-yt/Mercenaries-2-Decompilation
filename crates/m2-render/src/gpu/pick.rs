//! Choosing the GPU: `--gpu <index|name>` (m2-alpha) or the `M2_GPU`
//! environment variable picks the adapter; with neither, wgpu's own
//! high-performance pick is kept, as before.
//!
//! An index counts the hardware adapters in PCI bus order (the order
//! `nvidia-smi` numbers them), so `--gpu 1` is nvidia-smi's GPU 1. A name
//! is a case-insensitive part of the adapter's name (`A2000`). The dev
//! VM's game checks pin each run to the GPU of the lock slot they hold
//! (`m2-nightly`, `docs/game-check.md`).
//!
//! The window has a say: an adapter that can't present to its surface is
//! left out, and on Wayland a card can be offered by Vulkan yet be unable
//! to present there while it can through XWayland (seen on a hybrid Intel
//! and NVIDIA laptop). So every adapter left out is logged with why
//! ([`report`]), and a card asked for by `--gpu` that the Wayland window
//! can't have starts the game again on X11 ([`Choice::X11`]).
//!
//! Provenance: tooling for running several checks at once and for Linux
//! (invented); nothing here is a game rule.

use std::sync::OnceLock;

/// The environment variable read when `--gpu` is not given.
pub const ENV: &str = "M2_GPU";

static CHOICE: OnceLock<String> = OnceLock::new();

/// Sets the choice for every backend made from now on (m2-alpha's
/// `--gpu`); it wins over [`ENV`]. The first call counts.
pub fn set_choice(selector: &str) {
    let _ = CHOICE.set(selector.to_string());
}

/// The choice in force: `--gpu`, else [`ENV`], else none.
pub fn choice() -> Option<String> {
    CHOICE
        .get()
        .cloned()
        .or_else(|| std::env::var(ENV).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// What a choice asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Selector {
    /// The n-th hardware adapter in PCI bus order.
    Index(usize),
    /// The first adapter (in that order) whose name contains this,
    /// ignoring case.
    Name(String),
}

impl Selector {
    pub fn parse(s: &str) -> Self {
        let s = s.trim();
        s.parse()
            .map_or_else(|_| Self::Name(s.to_string()), Self::Index)
    }
}

/// One adapter as the pick sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub name: String,
    /// `bus:device.function` where the backend gives it, else empty.
    pub pci_bus_id: String,
    pub backend: String,
    /// A software rasteriser: never picked by index.
    pub cpu: bool,
    /// A discrete GPU, the kind the default pick prefers.
    pub discrete: bool,
    /// Can draw to the window's surface (always true offscreen).
    pub usable: bool,
}

/// The hardware adapters in slot order, as indices into `cands`: CPU and
/// unusable ones left out, each device once (the first backend that
/// lists it; an entry with no bus id is dropped when one with the same
/// name has one), sorted by PCI bus id with entries lacking one last in
/// the order given.
pub fn order(cands: &[Candidate]) -> Vec<usize> {
    let mut seen: Vec<String> = Vec::new();
    let mut out: Vec<usize> = Vec::new();
    // Vulkan's entry for a card first: the backend every check has run
    // on (a Direct3D 12 run on the A2000 panicked at start, PR #1155).
    let mut walk: Vec<usize> = (0..cands.len()).collect();
    walk.sort_by_key(|&i| cands[i].backend != "Vulkan");
    for i in walk {
        let c = &cands[i];
        if c.cpu || !c.usable {
            continue;
        }
        let key = if c.pci_bus_id.is_empty() {
            if cands
                .iter()
                .any(|o| !o.cpu && o.usable && !o.pci_bus_id.is_empty() && o.name == c.name)
            {
                continue;
            }
            // Two identical cards on one backend stay two.
            let k = cands[..i]
                .iter()
                .filter(|o| o.name == c.name && o.backend == c.backend)
                .count();
            format!("{}#{k}", c.name)
        } else {
            c.pci_bus_id.to_ascii_lowercase()
        };
        if !seen.contains(&key) {
            seen.push(key);
            out.push(i);
        }
    }
    out.sort_by_key(|&i| {
        let b = &cands[i].pci_bus_id;
        (b.is_empty(), b.to_ascii_lowercase())
    });
    out
}

/// The adapter a selector names, as an index into `cands`; `Err` says
/// what there is instead.
pub fn pick(cands: &[Candidate], sel: &Selector) -> Result<usize, String> {
    let ord = order(cands);
    let found = match sel {
        Selector::Index(n) => ord.get(*n).copied(),
        Selector::Name(s) => {
            let s = s.to_ascii_lowercase();
            ord.iter()
                .copied()
                .find(|&i| cands[i].name.to_ascii_lowercase().contains(&s))
        }
    };
    found.ok_or_else(|| {
        let list: Vec<String> = ord
            .iter()
            .enumerate()
            .map(|(k, &i)| format!("{k}: {} ({})", cands[i].name, cands[i].backend))
            .collect();
        format!(
            "no GPU matches {sel:?}; there is {}",
            if list.is_empty() {
                "none".to_string()
            } else {
                list.join(", ")
            }
        )
    })
}

/// The window system the surface to draw on belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowSystem {
    /// Wayland; `x11` when an X server (XWayland) is there too
    /// (`DISPLAY` is set).
    Wayland { x11: bool },
    /// Anything else (Windows, Android, X11), or no window.
    Other,
}

impl WindowSystem {
    fn window(self) -> &'static str {
        match self {
            Self::Wayland { .. } => "this Wayland window",
            Self::Other => "this window",
        }
    }
}

/// What to do about a choice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Choice {
    /// This adapter, an index into the candidates.
    Use(usize),
    /// The Wayland window can't have the GPU asked for: start again on
    /// X11. The text says why.
    X11(String),
    /// The Wayland window can't have the GPU asked for and there is no X
    /// server: wgpu's own pick, saying why, so the game still starts.
    Default(String),
    /// No such adapter.
    Fail(String),
}

/// The candidates as if the window took every one.
fn all_usable(cands: &[Candidate]) -> Vec<Candidate> {
    cands
        .iter()
        .map(|c| Candidate {
            usable: true,
            ..c.clone()
        })
        .collect()
}

/// What the choice `sel` comes to on a window of `system`. Off Wayland
/// this is [`pick`]. On Wayland `sel` names a card among all offered,
/// refused ones counted too, so an index means the same card before and
/// after a start again on X11.
pub fn choose(cands: &[Candidate], sel: &Selector, system: WindowSystem) -> Choice {
    let WindowSystem::Wayland { x11 } = system else {
        return pick(cands, sel).map_or_else(Choice::Fail, Choice::Use);
    };
    let wanted = pick(&all_usable(cands), sel);
    let refused = wanted.is_ok();
    let why = match wanted {
        Ok(w) if cands[w].usable => return Choice::Use(w),
        Ok(w) => format!(
            "{} was asked for but cannot present to this Wayland window \
             (its {} driver reports no support for the surface)",
            cands[w].name, cands[w].backend
        ),
        Err(e) => format!("on Wayland {e}"),
    };
    if x11 {
        Choice::X11(why)
    } else if refused {
        Choice::Default(format!(
            "{why}, and there is no X server to fall back to (DISPLAY is not set): \
             using the default GPU; install or enable XWayland to use that one"
        ))
    } else {
        Choice::Fail(why)
    }
}

/// Whether the window leaves out a hardware adapter.
pub fn left_out(cands: &[Candidate]) -> bool {
    cands.iter().any(|c| !c.cpu && !c.usable)
}

/// Every adapter wgpu offers, and why each is left out where it is, one
/// line each, for the log. A card wgpu hides itself (a driver that isn't
/// Vulkan conformant) or the Vulkan loader doesn't list can't be named.
pub fn report(cands: &[Candidate], system: WindowSystem) -> Vec<String> {
    // Numbered as [`choose`] reads an index.
    let ord = match system {
        WindowSystem::Wayland { .. } => order(&all_usable(cands)),
        WindowSystem::Other => order(cands),
    };
    let mut lines = vec![format!(
        "adapters wgpu offers for {}:{}",
        system.window(),
        if cands.is_empty() { " none" } else { "" }
    )];
    lines.extend(cands.iter().enumerate().map(|(i, c)| {
        let kind = if c.cpu {
            "software"
        } else if c.discrete {
            "discrete"
        } else {
            "not discrete"
        };
        let bus = if c.pci_bus_id.is_empty() {
            "?"
        } else {
            &c.pci_bus_id
        };
        let state = if c.cpu {
            "left out: a software rasteriser".to_string()
        } else if !c.usable {
            format!(
                "left out: cannot present to {} (no surface support from the {} driver)",
                system.window(),
                c.backend
            )
        } else if let Some(k) = ord.iter().position(|&o| o == i) {
            format!("usable as --gpu {k}")
        } else {
            "left out: another entry for a card listed here".to_string()
        };
        format!("  {} ({}, {kind}, bus {bus}): {state}", c.name, c.backend)
    }));
    lines
}

/// With no GPU asked for: what to tell the player when the Wayland window
/// left out a discrete GPU, which the default pick then drops.
pub fn hint(cands: &[Candidate], system: WindowSystem) -> Option<String> {
    let WindowSystem::Wayland { x11 } = system else {
        return None;
    };
    // Not one that another backend's entry can still present with.
    let dropped = cands.iter().find(|c| {
        c.discrete && !c.cpu && !c.usable && !cands.iter().any(|o| o.usable && o.name == c.name)
    })?;
    let name = &dropped.name;
    Some(if x11 {
        format!(
            "{name} cannot present to this Wayland window, so the default pick leaves it out; \
             to use it start with M2_GPU=\"{name}\" (or --gpu), which runs the game through XWayland"
        )
    } else {
        format!(
            "{name} cannot present to this Wayland window, so the default pick leaves it out; \
             it may work through XWayland (no X server now: DISPLAY is not set)"
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(name: &str, bus: &str, backend: &str) -> Candidate {
        Candidate {
            name: name.into(),
            pci_bus_id: bus.into(),
            backend: backend.into(),
            cpu: false,
            discrete: false,
            usable: true,
        }
    }

    /// The laptop: the Intel GPU and the RTX, which the window takes or
    /// not.
    fn laptop(rtx_usable: bool) -> Vec<Candidate> {
        let mut rtx = c("NVIDIA RTX A3000", "0000:01:00.0", "Vulkan");
        rtx.discrete = true;
        rtx.usable = rtx_usable;
        vec![c("Intel Iris Xe Graphics", "0000:00:02.0", "Vulkan"), rtx]
    }

    const WAYLAND: WindowSystem = WindowSystem::Wayland { x11: true };
    const NO_X: WindowSystem = WindowSystem::Wayland { x11: false };

    #[test]
    fn a_discrete_gpu_the_window_takes_is_used() {
        let l = laptop(true);
        for sel in ["NVIDIA", "1"] {
            for system in [WAYLAND, NO_X, WindowSystem::Other] {
                assert_eq!(choose(&l, &Selector::parse(sel), system), Choice::Use(1));
            }
        }
        assert!(!left_out(&l));
        assert_eq!(hint(&l, WAYLAND), None);
    }

    #[test]
    fn a_discrete_gpu_wayland_refuses_goes_to_x11() {
        let l = laptop(false);
        for sel in ["NVIDIA", "1"] {
            let Choice::X11(why) = choose(&l, &Selector::parse(sel), WAYLAND) else {
                panic!("{sel}");
            };
            assert!(why.contains("NVIDIA RTX A3000"), "{why}");
            assert!(why.contains("cannot present"), "{why}");
            assert!(matches!(
                choose(&l, &Selector::parse(sel), NO_X),
                Choice::Default(w) if w.contains("DISPLAY")
            ));
            // Elsewhere as before: an error naming what there is.
            assert!(matches!(
                choose(&l, &Selector::parse(sel), WindowSystem::Other),
                Choice::Fail(e) if e.contains("0: Intel Iris Xe Graphics (Vulkan)")
            ));
        }
        // The other GPU, asked for, stays on Wayland.
        assert_eq!(
            choose(&l, &Selector::parse("Intel"), WAYLAND),
            Choice::Use(0)
        );
    }

    #[test]
    fn a_refused_card_earlier_on_the_bus_keeps_the_numbers() {
        let mut l = vec![
            c("GPU A", "0000:01:00.0", "Vulkan"),
            c("GPU B", "0000:10:00.0", "Vulkan"),
            c("GPU C", "0000:20:00.0", "Vulkan"),
        ];
        l[0].usable = false;
        for system in [WAYLAND, NO_X] {
            assert_eq!(choose(&l, &Selector::Index(1), system), Choice::Use(1));
            assert_eq!(choose(&l, &Selector::Index(2), system), Choice::Use(2));
        }
        assert!(matches!(
            choose(&l, &Selector::Index(0), WAYLAND),
            Choice::X11(why) if why.contains("GPU A")
        ));
        let r = report(&l, WAYLAND);
        assert!(r[2].ends_with("usable as --gpu 1"), "{r:?}");
        assert!(r[3].ends_with("usable as --gpu 2"), "{r:?}");
    }

    #[test]
    fn a_gpu_not_offered_on_wayland_is_tried_on_x11() {
        let l = vec![laptop(true).remove(0)];
        let sel = Selector::parse("NVIDIA");
        assert!(matches!(choose(&l, &sel, WAYLAND), Choice::X11(_)));
        assert!(matches!(choose(&l, &sel, NO_X), Choice::Fail(_)));
    }

    #[test]
    fn the_report_names_every_adapter_and_why() {
        let mut l = laptop(false);
        let mut soft = c("llvmpipe", "", "Vulkan");
        soft.cpu = true;
        l.push(soft);
        l.push(c("Intel Iris Xe Graphics", "", "Gl"));
        assert!(left_out(&l));
        let r = report(&l, WAYLAND);
        assert_eq!(r.len(), 5, "{r:?}");
        assert!(r[1].ends_with("usable as --gpu 0"), "{r:?}");
        assert!(r[2].contains("RTX A3000 (Vulkan, discrete, bus 0000:01:00.0)"));
        assert!(r[2].contains("cannot present to this Wayland window"));
        assert!(r[3].contains("software rasteriser"), "{r:?}");
        assert!(r[4].contains("another entry"), "{r:?}");
        let h = hint(&l, WAYLAND).unwrap();
        assert!(h.contains("M2_GPU=\"NVIDIA RTX A3000\""), "{h}");
        assert!(hint(&l, NO_X).unwrap().contains("DISPLAY"));
        assert_eq!(hint(&l, WindowSystem::Other), None);
    }

    /// The dev VM as wgpu lists it: Vulkan with bus ids (the display's
    /// card first), then Direct3D 12 without, then a software one.
    fn vm() -> Vec<Candidate> {
        let mut warp = c("Microsoft Basic Render Driver", "", "Dx12");
        warp.cpu = true;
        vec![
            c("NVIDIA RTX A2000", "0000:08:00.0", "Vulkan"),
            c("Quadro P2000", "0000:06:00.0", "Vulkan"),
            c("NVIDIA RTX A2000", "", "Dx12"),
            c("Quadro P2000", "", "Dx12"),
            warp,
        ]
    }

    #[test]
    fn parses_index_or_name() {
        assert_eq!(Selector::parse(" 1 "), Selector::Index(1));
        assert_eq!(Selector::parse("A2000"), Selector::Name("A2000".into()));
    }

    #[test]
    fn index_is_pci_bus_order() {
        let v = vm();
        assert_eq!(order(&v), vec![1, 0]);
        assert_eq!(pick(&v, &Selector::Index(0)), Ok(1));
        assert_eq!(pick(&v, &Selector::Index(1)), Ok(0));
        assert!(pick(&v, &Selector::Index(2)).is_err());
    }

    #[test]
    fn name_ignores_case_and_prefers_the_bus_listed_entry() {
        let v = vm();
        assert_eq!(pick(&v, &Selector::Name("a2000".into())), Ok(0));
        assert_eq!(pick(&v, &Selector::Name("P2000".into())), Ok(1));
        let e = pick(&v, &Selector::Name("4090".into())).unwrap_err();
        assert!(e.contains("0: Quadro P2000 (Vulkan)"), "{e}");
        assert!(e.contains("1: NVIDIA RTX A2000 (Vulkan)"), "{e}");
    }

    #[test]
    fn software_and_unusable_adapters_are_never_picked() {
        let mut v = vm();
        v[1].usable = false;
        // Not through Vulkan: its Direct3D 12 entry stands in (no bus
        // id, so after the A2000).
        assert_eq!(order(&v), vec![0, 3]);
        v[3].usable = false;
        // Not at all: only the A2000 is left.
        assert_eq!(order(&v), vec![0]);
        assert!(pick(&v, &Selector::Name("Basic Render".into())).is_err());
    }

    #[test]
    fn vulkan_wins_over_direct3d_for_one_card() {
        let v = vec![
            c("NVIDIA RTX A2000", "0000:08:00.0", "Dx12"),
            c("NVIDIA RTX A2000", "0000:08:00.0", "Vulkan"),
        ];
        assert_eq!(order(&v), vec![1]);
        assert_eq!(pick(&v, &Selector::Name("A2000".into())), Ok(1));
    }

    #[test]
    fn without_bus_ids_identical_cards_stay_apart() {
        let v = vec![
            c("GPU X", "", "Dx12"),
            c("GPU X", "", "Dx12"),
            c("GPU Y", "", "Dx12"),
        ];
        assert_eq!(order(&v), vec![0, 1, 2]);
        assert_eq!(pick(&v, &Selector::Index(1)), Ok(1));
    }
}
