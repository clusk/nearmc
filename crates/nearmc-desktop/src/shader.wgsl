// Terminal grid shader: every cell background, glyph and decoration is one
// instanced quad. Positions are physical pixels relative to the pane origin.

struct Uniforms {
    viewport: vec2<f32>,
    origin: vec2<f32>,
    // Slide offset of a tab transition (the overlay pass stays put).
    shift: vec2<f32>,
    _pad: vec2<f32>,
};

@group(0) @binding(0) var<uniform> u: Uniforms;
@group(1) @binding(0) var atlas: texture_2d<f32>;
@group(1) @binding(1) var atlas_sampler: sampler;

struct VertexOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) color: vec4<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) @interpolate(flat) flags: u32,
};

fn corner(index: u32) -> vec2<f32> {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0),
        vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0),
    );
    return corners[index];
}

fn to_clip(px: vec2<f32>) -> vec4<f32> {
    let ndc = (px + u.origin + u.shift) / u.viewport * 2.0 - 1.0;
    return vec4<f32>(ndc.x, -ndc.y, 0.0, 1.0);
}

struct RectIn {
    @location(0) pos: vec2<f32>,
    @location(1) size: vec2<f32>,
    @location(2) color: vec4<f32>,
};

@vertex
fn vs_rect(@builtin(vertex_index) vi: u32, rect: RectIn) -> VertexOut {
    var out: VertexOut;
    out.clip = to_clip(rect.pos + corner(vi) * rect.size);
    out.color = rect.color;
    out.uv = vec2<f32>(0.0, 0.0);
    out.flags = 0u;
    return out;
}

@fragment
fn fs_rect(in: VertexOut) -> @location(0) vec4<f32> {
    return in.color;
}

struct GlyphIn {
    @location(0) pos: vec2<f32>,
    @location(1) size: vec2<f32>,
    @location(2) uv_pos: vec2<f32>,
    @location(3) uv_size: vec2<f32>,
    @location(4) color: vec4<f32>,
    @location(5) flags: u32,
};

@vertex
fn vs_glyph(@builtin(vertex_index) vi: u32, glyph: GlyphIn) -> VertexOut {
    let c = corner(vi);
    let atlas_size = vec2<f32>(textureDimensions(atlas));
    var out: VertexOut;
    out.clip = to_clip(glyph.pos + c * glyph.size);
    out.color = glyph.color;
    out.uv = (glyph.uv_pos + c * glyph.uv_size) / atlas_size;
    out.flags = glyph.flags;
    return out;
}

@fragment
fn fs_glyph(in: VertexOut) -> @location(0) vec4<f32> {
    let texel = textureSample(atlas, atlas_sampler, in.uv);
    if (in.flags & 1u) != 0u {
        // Color bitmap (emoji): use as-is.
        return texel;
    }
    return vec4<f32>(in.color.rgb, in.color.a * texel.a);
}
