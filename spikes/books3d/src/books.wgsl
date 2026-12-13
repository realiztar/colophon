// Hardcover books, one instance each, and their soft shadows.
//
// Space: pixels of the target, x to the right, y down, z toward the viewer.
// Each book has its own perspective, as CSS gives each element: tilting one
// looks the same wherever it sits in the grid.

struct Globals {
    // The target's size in pixels.
    viewport: vec2<f32>,
    // How far the eye stands from the books, in pixels.
    eye: f32,
    // 0: each book seen from in front of it; 1: all from the viewport's
    // centre, like a photograph of a shelf.
    shared_eye: f32,
    // Toward the light, normalised; w: unused.
    light: vec4<f32>,
    // x: shadow strength, y: softness, z: board, w: unused.
    shadow: vec4<f32>,
};

@group(0) @binding(0) var<uniform> globals: Globals;
@group(0) @binding(1) var covers: texture_2d_array<f32>;
@group(0) @binding(2) var cover_sampler: sampler;

// The room's light is a little cool,
// the lamp's warm: lit faces warm up, faces turned away cool down.
const AMBIENT: f32 = 0.45;
const DIFFUSE: f32 = 0.55;
const AMBIENT_TINT: vec3<f32> = vec3<f32>(0.97, 0.98, 1.0);
const LAMP_TINT: vec3<f32> = vec3<f32>(1.0, 0.95, 0.86);

struct Instance {
    // The centre of the book at rest, in pixels.
    @location(5) center: vec2<f32>,
    // Width, height and thickness in pixels.
    @location(6) size: vec3<f32>,
    // The columns of its rotation.
    @location(7) rot_x: vec3<f32>,
    @location(8) rot_y: vec3<f32>,
    @location(9) rot_z: vec3<f32>,
    // How far the cover is open (radians), the lift toward the viewer
    // (pixels), opacity, and the layer of its cover.
    @location(10) params: vec4<f32>,
};

// Where a point of a book lands, in clip space: its own perspective
// divides it by w, which keeps textures right across the face.
fn project(center: vec2<f32>, p: vec3<f32>) -> vec4<f32> {
    let eye = globals.eye;
    let w = (eye - p.z) / eye;
    let origin = mix(center, globals.viewport * 0.5, globals.shared_eye);
    let screen = origin + (center - origin + p.xy) / w;
    let ndc = vec2<f32>(screen.x / globals.viewport.x * 2.0 - 1.0, 1.0 - screen.y / globals.viewport.y * 2.0);
    // Nearer is smaller: depth 0.5 at the plane of the grid.
    let depth = 0.5 - p.z / (2.0 * eye);
    return vec4<f32>(ndc * w, depth * w, w);
}

fn screen_of(center: vec2<f32>, p: vec3<f32>) -> vec2<f32> {
    let eye = globals.eye;
    let w = (eye - p.z) / eye;
    let origin = mix(center, globals.viewport * 0.5, globals.shared_eye);
    return origin + (center - origin + p.xy) / w;
}

fn rotation(i: Instance) -> mat3x3<f32> {
    return mat3x3<f32>(i.rot_x, i.rot_y, i.rot_z);
}

struct BookOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) @interpolate(flat) material: u32,
    @location(3) @interpolate(flat) layer: i32,
    @location(4) @interpolate(flat) opacity: f32,
    // Position across the thickness, in pixels: the lines of the pages.
    @location(5) depth_px: f32,
    // Toward the eye, for the gloss: it moves across a cover as the book
    // turns, and differs from book to book along the shelf.
    @location(6) view: vec3<f32>,
};

@vertex
fn vs_book(
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) material: u32,
    @location(4) part: u32,
    i: Instance,
) -> BookOut {
    var p = position * i.size;
    // Normals scale by the inverse: a thin face keeps its own direction.
    var n = normal / i.size;
    if part == 1u {
        // The front board turns on the spine.
        let a = i.params.x;
        let c = cos(a);
        let s = sin(a);
        let hinge = vec3<f32>(-0.5 * i.size.x, 0.0, (0.5 - 0.5 * globals.shadow.z) * i.size.z);
        let d = p - hinge;
        p = hinge + vec3<f32>(d.x * c - d.z * s, d.y, d.x * s + d.z * c);
        n = vec3<f32>(n.x * c - n.z * s, n.y, n.x * s + n.z * c);
    }
    let r = rotation(i);
    p = r * p + vec3<f32>(0.0, 0.0, i.params.y);

    var out: BookOut;
    out.clip = project(i.center, p);
    out.normal = r * n;
    out.uv = uv;
    out.material = material;
    out.layer = i32(i.params.w);
    out.opacity = i.params.z;
    out.depth_px = position.z * i.size.z;
    let origin = mix(i.center, globals.viewport * 0.5, globals.shared_eye);
    out.view = vec3<f32>(origin - (i.center + p.xy), globals.eye - p.z);
    return out;
}

@fragment
fn fs_book(in: BookOut) -> @location(0) vec4<f32> {
    // Sampled before any branch: derivatives need every pixel of the quad.
    let art = textureSample(covers, cover_sampler, in.uv, in.layer).rgb;
    let lines = fwidth(in.depth_px);

    var albedo = art;
    var gloss = 0.0;
    switch in.material {
        case 0u: {
            gloss = 1.0;
        }
        case 1u: {
            albedo = art * 0.8;
        }
        case 2u: {
            albedo = vec3<f32>(0.92, 0.9, 0.85);
        }
        case 3u: {
            albedo = vec3<f32>(0.97, 0.96, 0.93);
        }
        case 4u: {
            // A line every 3 pixels, faded out when they get denser than
            // the pixels: no moiré.
            let line = 0.5 + 0.5 * cos(in.depth_px * 2.1);
            let fade = clamp(1.5 - lines, 0.0, 1.0);
            albedo = vec3<f32>(0.95, 0.93, 0.88) * (1.0 - 0.08 * line * fade);
        }
        case 5u: {
            albedo = art * 0.9;
            gloss = 0.6;
        }
        case 6u: {
            // The smallest mip level: the cover's average colour.
            albedo = textureSampleLevel(covers, cover_sampler, vec2<f32>(0.5), in.layer, 16.0).rgb * 0.8;
        }
        default: {}
    }

    let n = normalize(in.normal);
    let l = globals.light.xyz;
    // Divided by what a cover facing the viewer gets, colour by colour: at
    // rest the art shows as it is, and turning it warms or cools it.
    let rest = AMBIENT * AMBIENT_TINT + DIFFUSE * max(l.z, 0.0) * LAMP_TINT;
    let light = (AMBIENT * AMBIENT_TINT + DIFFUSE * max(dot(n, l), 0.0) * LAMP_TINT) / rest;
    let half_way = normalize(l + normalize(in.view));
    let facing = max(dot(n, half_way), 0.0);
    // A laminated jacket: a broad sheen and a tighter highlight.
    let shine = (0.05 * pow(facing, 16.0) + 0.14 * pow(facing, 70.0)) * gloss;
    let color = min(albedo * light + shine * LAMP_TINT, vec3<f32>(1.0));
    // Premultiplied alpha.
    return vec4<f32>(color * in.opacity, in.opacity);
}

struct ShadowOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) pixel: vec2<f32>,
    // The book's outline on the grid, pushed away from the light: four
    // corners in order, for the contact shadow and the softer ambient one.
    @location(1) @interpolate(flat) contact_ab: vec4<f32>,
    @location(2) @interpolate(flat) contact_cd: vec4<f32>,
    @location(3) @interpolate(flat) ambient_ab: vec4<f32>,
    @location(4) @interpolate(flat) ambient_cd: vec4<f32>,
    // Blur and strength of each: contact, then ambient.
    @location(5) @interpolate(flat) soft: vec4<f32>,
};

@vertex
fn vs_shadow(@builtin(vertex_index) index: u32, i: Instance) -> ShadowOut {
    let r = rotation(i);
    let away = -globals.light.xy / max(globals.light.z, 0.2);
    // At rest the back cover lies on the grid.
    let ground = -0.5 * i.size.z;
    var contact: array<vec2<f32>, 4>;
    var ambient: array<vec2<f32>, 4>;
    var lo = vec2<f32>(1e9);
    var hi = vec2<f32>(-1e9);
    var height = 0.0;
    for (var k = 0u; k < 4u; k++) {
        // The back cover's corners, in order round it.
        let x = select(-0.5, 0.5, k == 1u || k == 2u);
        let y = select(-0.5, 0.5, k >= 2u);
        let p = r * (vec3<f32>(x, y, -0.5) * i.size) + vec3<f32>(0.0, 0.0, i.params.y);
        let s = screen_of(i.center, p);
        // A corner higher above the grid casts its shadow farther.
        let rise = max(p.z - ground, 0.0) + 2.0;
        contact[k] = s + away * rise * 0.5;
        ambient[k] = s + away * rise;
        height += rise * 0.25;
        lo = min(lo, min(s, ambient[k]));
        hi = max(hi, max(s, ambient[k]));
    }
    let soft = globals.shadow.y;
    let strength = globals.shadow.x * i.params.z;
    let blur = vec2<f32>((1.0 + 0.2 * height) * soft, (6.0 + 0.5 * height) * soft);

    let margin = vec2<f32>(blur.y + 2.0);
    let corner = vec2<f32>(f32(index & 1u), f32(index >> 1u));
    let pixel = mix(lo - margin, hi + margin, corner);
    var out: ShadowOut;
    out.clip = vec4<f32>(pixel.x / globals.viewport.x * 2.0 - 1.0, 1.0 - pixel.y / globals.viewport.y * 2.0, 1.0, 1.0);
    out.pixel = pixel;
    out.contact_ab = vec4<f32>(contact[0], contact[1]);
    out.contact_cd = vec4<f32>(contact[2], contact[3]);
    out.ambient_ab = vec4<f32>(ambient[0], ambient[1]);
    out.ambient_cd = vec4<f32>(ambient[2], ambient[3]);
    out.soft = vec4<f32>(blur.x, blur.y, 0.32 * strength * (1.0 - smoothstep(0.0, 80.0, height)), 0.22 * strength);
    return out;
}

// Distance from p to the line through a and b, positive on the outer side
// of a quad whose corners turn the way `turn` says.
fn edge(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>, turn: f32) -> f32 {
    let e = b - a;
    let n = vec2<f32>(e.y, -e.x) * turn / max(length(e), 1e-4);
    return dot(p - a, n);
}

// Signed distance to a convex quad, negative inside; exact along the
// edges, a little short near the corners, which a blur hides.
fn quad_distance(p: vec2<f32>, ab: vec4<f32>, cd: vec4<f32>) -> f32 {
    let a = ab.xy;
    let b = ab.zw;
    let c = cd.xy;
    let d = cd.zw;
    let area = (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
    let turn = select(-1.0, 1.0, area > 0.0);
    return max(max(edge(p, a, b, turn), edge(p, b, c, turn)), max(edge(p, c, d, turn), edge(p, d, a, turn)));
}

@fragment
fn fs_shadow(in: ShadowOut) -> @location(0) vec4<f32> {
    let contact = in.soft.z * (1.0 - smoothstep(-in.soft.x, in.soft.x, quad_distance(in.pixel, in.contact_ab, in.contact_cd)));
    let ambient = in.soft.w * (1.0 - smoothstep(-in.soft.y, in.soft.y, quad_distance(in.pixel, in.ambient_ab, in.ambient_cd)));
    let alpha = 1.0 - (1.0 - contact) * (1.0 - ambient);
    return vec4<f32>(0.0, 0.0, 0.0, alpha);
}
