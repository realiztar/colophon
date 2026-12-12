//! The one mesh every book is drawn with: a hardcover in a unit box, which
//! each instance scales to its cover's size and thickness.
//!
//! Book space: x to the right (the spine at -0.5), y down (the head at
//! -0.5), z toward the viewer (the front cover at +0.5), as on screen.

use bytemuck::{Pod, Zeroable};

/// What a face is made of; the shader picks its colour by this number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Material {
    /// The front cover's art.
    Cover = 0,
    /// The edges of the boards, wrapped in the cover's cloth.
    BoardEdge = 1,
    /// The inside of the boards.
    Endpaper = 2,
    /// The first page, under the front cover.
    Page = 3,
    /// The edges of the pages.
    PageEdges = 4,
    Spine = 5,
    /// The back cover: the cover's average colour.
    Back = 6,
}

/// Which part of the book a vertex belongs to: the front board turns on
/// the spine when the book opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Part {
    Fixed = 0,
    FrontBoard = 1,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct Vertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    /// Where the face samples the cover art.
    pub uv: [f32; 2],
    pub material: u32,
    pub part: u32,
}

/// Each board's share of the book's thickness.
pub const BOARD: f32 = 0.09;
/// How far the boards stand out from the pages at the fore-edge, as a share
/// of the width, and at the head and tail, as a share of the height.
pub const SQUARE_X: f32 = 0.025;
pub const SQUARE_Y: f32 = 0.016;
/// The spine's share of the width.
pub const SPINE: f32 = 0.012;

#[derive(Debug)]
pub struct Mesh {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u16>,
}

/// A face of an axis-aligned box: its outward normal axis and sign.
#[derive(Clone, Copy)]
enum Side {
    Front,
    Back,
    Left,
    Right,
    Top,
    Bottom,
}

impl Side {
    fn normal(self) -> [f32; 3] {
        match self {
            Side::Front => [0.0, 0.0, 1.0],
            Side::Back => [0.0, 0.0, -1.0],
            Side::Left => [-1.0, 0.0, 0.0],
            Side::Right => [1.0, 0.0, 0.0],
            Side::Top => [0.0, -1.0, 0.0],
            Side::Bottom => [0.0, 1.0, 0.0],
        }
    }
}

/// How a face maps the cover art.
#[derive(Clone, Copy)]
enum Uv {
    /// The art across the face, as seen from the front.
    Art,
    /// One column of the art at this u, stretched over the face.
    Column(f32),
    /// One row of the art at this v.
    Row(f32),
    None,
}

impl Mesh {
    pub fn book() -> Mesh {
        let mut mesh = Mesh { vertices: Vec::new(), indices: Vec::new() };
        let (left, right, top, bottom) = (-0.5, 0.5, -0.5, 0.5);
        let (back, front) = (-0.5, 0.5);
        let board = |z0: f32, z1: f32| ([left, top, z0], [right, bottom, z1]);

        // Front board: the art outside, the endpaper inside, cloth on the
        // edges. It turns on the spine.
        let (lo, hi) = board(front - BOARD, front);
        let part = Part::FrontBoard;
        mesh.face(lo, hi, Side::Front, Material::Cover, Uv::Art, part);
        mesh.face(lo, hi, Side::Back, Material::Endpaper, Uv::None, part);
        mesh.face(lo, hi, Side::Right, Material::BoardEdge, Uv::Column(0.99), part);
        mesh.face(lo, hi, Side::Left, Material::BoardEdge, Uv::Column(0.01), part);
        mesh.face(lo, hi, Side::Top, Material::BoardEdge, Uv::Row(0.01), part);
        mesh.face(lo, hi, Side::Bottom, Material::BoardEdge, Uv::Row(0.99), part);

        // Back board.
        let (lo, hi) = board(back, back + BOARD);
        let part = Part::Fixed;
        mesh.face(lo, hi, Side::Back, Material::Back, Uv::None, part);
        mesh.face(lo, hi, Side::Front, Material::Endpaper, Uv::None, part);
        mesh.face(lo, hi, Side::Right, Material::BoardEdge, Uv::Column(0.99), part);
        mesh.face(lo, hi, Side::Top, Material::BoardEdge, Uv::Row(0.01), part);
        mesh.face(lo, hi, Side::Bottom, Material::BoardEdge, Uv::Row(0.99), part);

        // Spine: the cover's left edge, wrapped round from the front.
        let (lo, hi) = ([left, top, back], [left + SPINE, bottom, front]);
        mesh.face(lo, hi, Side::Left, Material::Spine, Uv::Column(0.02), part);
        mesh.face(lo, hi, Side::Top, Material::BoardEdge, Uv::Row(0.01), part);
        mesh.face(lo, hi, Side::Bottom, Material::BoardEdge, Uv::Row(0.99), part);

        // Pages, set in from the boards.
        let lo = [left + SPINE, top + SQUARE_Y, back + BOARD];
        let hi = [right - SQUARE_X, bottom - SQUARE_Y, front - BOARD];
        mesh.face(lo, hi, Side::Front, Material::Page, Uv::None, part);
        mesh.face(lo, hi, Side::Right, Material::PageEdges, Uv::None, part);
        mesh.face(lo, hi, Side::Top, Material::PageEdges, Uv::None, part);
        mesh.face(lo, hi, Side::Bottom, Material::PageEdges, Uv::None, part);
        mesh
    }

    /// Adds one face of the box from `lo` to `hi`, wound counter-clockwise
    /// round its outward normal.
    fn face(&mut self, lo: [f32; 3], hi: [f32; 3], side: Side, material: Material, uv: Uv, part: Part) {
        let normal = side.normal();
        // The axis the face looks along, and the two it spans.
        let axis = normal.iter().position(|&n| n != 0.0).expect("a unit normal");
        let (a, b) = ((axis + 1) % 3, (axis + 2) % 3);
        let level = if normal[axis] > 0.0 { hi[axis] } else { lo[axis] };
        let corner = |s: f32, t: f32| {
            let mut p = [0.0; 3];
            p[axis] = level;
            p[a] = if s > 0.0 { hi[a] } else { lo[a] };
            p[b] = if t > 0.0 { hi[b] } else { lo[b] };
            p
        };
        let mut corners = [corner(0.0, 0.0), corner(1.0, 0.0), corner(1.0, 1.0), corner(0.0, 1.0)];
        // (a, b, axis) is a right-handed frame: this order is counter-clockwise
        // round +axis. Reverse it for faces that look along -axis.
        if normal[axis] < 0.0 {
            corners.reverse();
        }
        let base = self.vertices.len() as u16;
        for position in corners {
            let (x, y) = (position[0] + 0.5, position[1] + 0.5);
            let uv = match uv {
                Uv::Art => [x, y],
                Uv::Column(u) => [u, y],
                Uv::Row(v) => [x, v],
                Uv::None => [0.5, 0.5],
            };
            self.vertices.push(Vertex { position, normal, uv, material: material as u32, part: part as u32 });
        }
        self.indices.extend([0, 1, 2, 0, 2, 3].map(|i| base + i));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
        [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
    }

    fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
        [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
    }

    #[test]
    fn every_triangle_winds_round_its_normal() {
        let mesh = Mesh::book();
        for triangle in mesh.indices.chunks(3) {
            let [a, b, c] = [0, 1, 2].map(|i| mesh.vertices[triangle[i] as usize]);
            let turn = cross(sub(b.position, a.position), sub(c.position, a.position));
            let along: f32 = turn.iter().zip(a.normal).map(|(t, n)| t * n).sum();
            assert!(along > 0.0, "triangle {triangle:?} winds the wrong way");
        }
    }

    #[test]
    fn the_cover_art_is_upright() {
        let mesh = Mesh::book();
        let cover: Vec<_> = mesh.vertices.iter().filter(|v| v.material == Material::Cover as u32).collect();
        assert_eq!(cover.len(), 4);
        for v in cover {
            // Left of the cover is u = 0, its head (y = -0.5) is v = 0.
            assert_eq!(v.uv, [v.position[0] + 0.5, v.position[1] + 0.5]);
            assert_eq!(v.position[2], 0.5);
        }
    }
}
