//! Shape functions on the 16-unit grid for the colour art, and the layers made of them.

/// What a layer is for; high contrast collapses roles to two colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// Back, front, page, can, frame: the main mass of the art.
    Body,
    /// A folded corner or a band cut into the body.
    Fold,
    /// A badge or a screen set into the body.
    Inset,
    /// A white mark on a body.
    MarkOnBody,
    /// A white mark on an inset.
    MarkOnInset,
    /// The drive led (decoration, not a state).
    Led,
}

/// A filled shape, in 16-unit grid coordinates (y down).
#[derive(Clone, Copy, Debug)]
pub enum Shape {
    /// Rounded rectangle `x, y, w, h, radius`, kept only where `y0 <= y < y1`.
    RRect(f32, f32, f32, f32, f32, f32, f32),
    /// Circle `cx, cy, r`.
    Circle(f32, f32, f32),
    /// Filled polygon (even-odd).
    Poly(&'static [(f32, f32)]),
    /// Open polyline stroked `width` units wide with round caps and joins (repeat the first point to close it).
    Line(&'static [(f32, f32)], f32),
}

/// One layer: a shape, its colour 0xRRGGBB and its role.
#[derive(Clone, Copy, Debug)]
pub struct Layer {
    pub shape: Shape,
    pub rgb: u32,
    pub role: Role,
}

const NONE_LO: f32 = -1.0e6;
const NONE_HI: f32 = 1.0e6;

/// A rounded rectangle.
pub const fn rr(x: f32, y: f32, w: f32, h: f32, r: f32) -> Shape {
    Shape::RRect(x, y, w, h, r, NONE_LO, NONE_HI)
}

/// A rounded rectangle cut to the rows `y0..y1`.
pub const fn rr_cut(x: f32, y: f32, w: f32, h: f32, r: f32, y0: f32, y1: f32) -> Shape {
    Shape::RRect(x, y, w, h, r, y0, y1)
}

/// A layer.
pub const fn layer(shape: Shape, rgb: u32, role: Role) -> Layer {
    Layer { shape, rgb, role }
}

fn seg_dist2(px: f32, py: f32, a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    let t = if len2 <= 0.0 { 0.0 } else { (((px - a.0) * dx + (py - a.1) * dy) / len2).clamp(0.0, 1.0) };
    let (qx, qy) = (a.0 + t * dx - px, a.1 + t * dy - py);
    qx * qx + qy * qy
}

impl Shape {
    /// True if the point (unit coordinates) is inside the shape.
    pub fn hit(&self, px: f32, py: f32) -> bool {
        match *self {
            Shape::RRect(x, y, w, h, r, y0, y1) => {
                if py < y0 || py >= y1 || px < x || px > x + w || py < y || py > y + h {
                    return false;
                }
                let (cx, cy) = (x + w / 2.0, y + h / 2.0);
                let dx = ((px - cx).abs() - (w / 2.0 - r)).max(0.0);
                let dy = ((py - cy).abs() - (h / 2.0 - r)).max(0.0);
                dx * dx + dy * dy <= r * r
            }
            Shape::Circle(cx, cy, r) => (px - cx) * (px - cx) + (py - cy) * (py - cy) <= r * r,
            Shape::Poly(pts) => {
                let mut inside = false;
                let mut j = pts.len().wrapping_sub(1);
                for i in 0..pts.len() {
                    let (a, b) = (pts[i], pts[j]);
                    if (a.1 > py) != (b.1 > py) && px < (b.0 - a.0) * (py - a.1) / (b.1 - a.1) + a.0 {
                        inside = !inside;
                    }
                    j = i;
                }
                inside
            }
            Shape::Line(pts, w) => {
                let r2 = w * w / 4.0;
                pts.windows(2).any(|s| seg_dist2(px, py, s[0], s[1]) <= r2)
            }
        }
    }
}
