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
//! Provenance: tooling for running several checks at once (invented);
//! nothing here is a game rule.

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

#[cfg(test)]
mod tests {
    use super::*;

    fn c(name: &str, bus: &str, backend: &str) -> Candidate {
        Candidate {
            name: name.into(),
            pci_bus_id: bus.into(),
            backend: backend.into(),
            cpu: false,
            usable: true,
        }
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
