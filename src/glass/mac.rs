//! On a Mac, looking at the screen needs a permission that's far too much for a music app. So
//! the glass is made in front of the dark here, with the cover's colours in it. The Mac then
//! puts what's really behind it there, blurred, without telling the app. (See `see_through`.)

use crate::draw::Rc;
use crate::sys::DARK;

pub fn leave_out(_: [isize; 2], out: bool) -> bool {
    out
}

pub fn copy(area: Rc) -> Option<Vec<u32>> {
    Some(vec![DARK; (area.w.max(0) * area.h.max(0)) as usize])
}
