//! What shows of a gun's magazine as she changes it: gone from the gun,
//! the new one in her left hand, the old one falling.

use m2_math::glam::Mat4;

/// The magazines that show, or do not, round the gun in her hands.
#[derive(Clone, Debug, Default)]
pub struct Magazines {
    /// The gun templates whose magazine is out: not drawn in the gun.
    out: Vec<u32>,
    /// The model of the magazine in her left hand.
    in_hand: Option<u32>,
    falling: Vec<Falling>,
}

/// A magazine thrown out of a gun.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Falling {
    /// Its gun's model (the magazine is a part of it).
    pub gun: u32,
    /// Where that gun's model is drawn for it, world space.
    pub at: Mat4,
}

impl Magazines {
    /// Whether gun `template`'s magazine is out of it.
    pub fn is_out(&self, template: Option<u32>) -> bool {
        template.is_some_and(|t| self.out.contains(&t))
    }

    /// The model of the magazine in her left hand, if one is there.
    pub fn in_hand(&self) -> Option<u32> {
        self.in_hand
    }

    /// Those falling.
    pub fn falling(&self) -> &[Falling] {
        &self.falling
    }
}
