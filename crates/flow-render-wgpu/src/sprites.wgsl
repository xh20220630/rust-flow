struct Camera {
    pan: vec2f, size: vec2f, zoom: f32, selected: u32, segments: u32, scale: f32,
}
@group(0) @binding(0) var<uniform> camera: Camera;
@group(0) @binding(1) var atlas: texture_2d_array<f32>;
@group(0) @binding(2) var linear_sampler: sampler;

struct Vertex {
    @builtin(position) position: vec4f,
    @location(0) texel: vec2f,
    @location(1) world: vec2f,
    @location(2) @interpolate(flat) tile: vec4f,
    @location(3) @interpolate(flat) style: vec4f,
    @location(4) @interpolate(flat) clip: vec4f,
}

@vertex fn vs(@builtin(vertex_index) index: u32,
              @location(0) origin_dx: vec4f, @location(1) dy_uv: vec4f,
              @location(2) size_page_alpha: vec4f, @location(3) clip: vec4f,
              @location(4) options: vec2f) -> Vertex {
    let uv = array<vec2f, 6>(vec2f(0,0),vec2f(1,0),vec2f(0,1),
                            vec2f(0,1),vec2f(1,0),vec2f(1,1))[index];
    let world = origin_dx.xy + origin_dx.zw * uv.x + dy_uv.xy * uv.y;
    let screen = (world * camera.zoom + camera.pan) / camera.size;
    var out: Vertex;
    out.position = vec4f(screen * vec2f(2,-2) + vec2f(-1,1),0,1);
    out.texel = dy_uv.zw + uv * size_page_alpha.xy;
    out.world = world;
    out.tile = vec4f(dy_uv.zw + 0.5, dy_uv.zw + size_page_alpha.xy - 0.5);
    out.style = vec4f(size_page_alpha.zw, options);
    out.clip = clip;
    return out;
}

@fragment fn fs(v: Vertex) -> @location(0) vec4f {
    var alpha = v.style.y;
    if v.style.w >= 0.0 {
        let half_size = (v.clip.zw - v.clip.xy) * 0.5;
        let r = min(v.style.w, min(half_size.x, half_size.y));
        let q = abs(v.world - v.clip.xy - half_size) - half_size + r;
        let dist = length(max(q, vec2f(0))) + min(max(q.x, q.y), 0.0) - r;
        alpha *= clamp(0.5 - dist * camera.zoom * camera.scale, 0.0, 1.0);
    }
    let texel = select(floor(v.texel) + 0.5, v.texel, v.style.z > 0.0);
    let uv = clamp(texel, v.tile.xy, v.tile.zw) / vec2f(textureDimensions(atlas));
    return textureSampleLevel(atlas, linear_sampler, uv, i32(v.style.x), 0.0) * alpha;
}
