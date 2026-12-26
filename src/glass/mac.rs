//! On a Mac, looking at the screen needs a permission that's far too much for a music app. So
//! the glass has nothing behind it but the dark, and the cover's colours in it.

use crate::draw::Rc;

const DARK: u32 = 0x1c1c22;

pub fn leave_out(_: [isize; 2], out: bool) -> bool {
    out
}

pub fn copy(area: Rc) -> Option<Vec<u32>> {
    Some(vec![DARK; (area.w.max(0) * area.h.max(0)) as usize])
}
