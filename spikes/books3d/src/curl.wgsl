// A page that turns by curling: past a fold line it rolls up round a
// cylinder lying on the page, and what rolled over the top lies flat
// upside down, its back up. Seen from straight above, each pixel finds the
// paper over it: the back of the page (the flap, then the cylinder's far
// half), its printed side (the cylinder's near half, then the page still
// flat), or the page below, shaded where the curl stands over it.
//
// One triangle covers the target; everything happens per pixel. Space:
// pixels of the target, x to the right, y down.

struct Curl {
    // The target's size in pixels; the pages stretch to it.
    size: vec2<f32>,
    // A point of the fold line, in pixels.
    origin: vec2<f32>,
    // Across the fold, toward the edge that lifts: unit length.
    dir: vec2<f32>,
    // The cylinder's radius in pixels, and how dark the curl's shadows are.
    radius: f32,
    shadow: f32,
    // The back of the paper, premultiplied: the print shows through it a
    // little.
    paper: vec4<f32>,
};

@group(0) @binding(0) var<uniform> curl: Curl;
// The page that curls, and the one under it.
@group(0) @binding(1) var front: texture_2d<f32>;
@group(0) @binding(2) var below: texture_2d<f32>;
@group(0) @binding(3) var pages: sampler;

const PI: f32 = 3.14159265;
// How much of the print shows through the back of the paper.
const SHOW_THROUGH: f32 = 0.14;

@vertex
fn vs_curl(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    // (-1, 1), (3, 1), (-1, -3): one triangle over the whole target.
    let corner = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(corner.x * 2.0 - 1.0, 1.0 - corner.y * 2.0, 0.0, 1.0);
}

// Where the line `base + u * curl.dir` crosses the page: the range of u
// that is paper. Empty (x > y) when the line misses the page.
fn paper_span(base: vec2<f32>) -> vec2<f32> {
    var low = -1e9;
    var high = 1e9;
    for (var axis = 0; axis < 2; axis++) {
        let d = curl.dir[axis];
        let b = base[axis];
        if abs(d) > 1e-5 {
            let a = (0.0 - b) / d;
            let c = (curl.size[axis] - b) / d;
            low = max(low, min(a, c));
            high = min(high, max(a, c));
        } else if b < 0.0 || b > curl.size[axis] {
            high = -1e9;
        }
    }
    return vec2<f32>(low, high);
}

// How much of a pixel at arc length `u` is paper: soft over one pixel at
// the page's edges.
fn on_paper(u: f32, span: vec2<f32>) -> f32 {
    return clamp(min(u - span.x, span.y - u) + 0.5, 0.0, 1.0);
}

fn page(texture: texture_2d<f32>, p: vec2<f32>) -> vec4<f32> {
    return textureSampleLevel(texture, pages, p / curl.size, 0.0);
}

// An opaque layer over `under`, covering `cover` of the pixel.
fn over(under: vec4<f32>, layer: vec4<f32>, cover: f32) -> vec4<f32> {
    return mix(under, layer, cover);
}

@fragment
fn fs_curl(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let s = position.xy;
    let r = max(curl.radius, 1.0);
    // How far past the fold, and the point of the fold line across from s.
    let t = dot(s - curl.origin, curl.dir);
    let base = s - t * curl.dir;
    let span = paper_span(base);
    // How much paper this line lifts: none, no shadow.
    let lifted = clamp((span.y - max(span.x, 0.0)) / (0.5 * r), 0.0, 1.0);
    // The cylinder's outline, soft over one pixel.
    let within = clamp(r - t + 0.5, 0.0, 1.0);

    // The page below, in the curl's shadow: darkest under the cylinder,
    // fading past it.
    var color = page(below, s);
    let reach = max(t - 0.5 * r, 0.0) / (0.55 * r);
    color = vec4<f32>(color.rgb * (1.0 - curl.shadow * lifted * exp(-reach)), color.a);

    // The printed side: flat before the fold, then up the cylinder's near
    // half, turning away from the light.
    if t < r {
        var u = t;
        var shade = 1.0;
        if t > 0.0 {
            let angle = asin(min(t / r, 1.0));
            u = r * angle;
            shade = 0.6 + 0.4 * cos(angle);
        } else if span.y > PI * r {
            // The flap's shadow, just past its edge.
            let gap = max(PI * r - t - span.y, 0.0);
            shade = 1.0 - 0.6 * curl.shadow * exp(-gap / (0.35 * r));
        }
        let print = page(front, base + u * curl.dir);
        color = over(color, vec4<f32>(print.rgb * shade, print.a), on_paper(u, span) * within);
    }

    // The back: the cylinder's far half, then the flap lying over the
    // page, lit from above.
    if t < r {
        var u = PI * r - t;
        var shade = 1.0;
        if t > 0.0 {
            let angle = PI - asin(min(t / r, 1.0));
            u = r * angle;
            shade = 0.7 + 0.3 * -cos(angle);
        }
        let print = page(front, base + u * curl.dir);
        let back = mix(curl.paper, print, SHOW_THROUGH);
        color = over(color, vec4<f32>(back.rgb * shade, back.a), on_paper(u, span) * within);
    }
    return color;
}
