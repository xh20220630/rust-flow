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

// 自定义画布按原始 18 个 f32 的紧凑格式读取，避免 vec4 结构体补齐到 80 字节。
// 连续六个顶点属于同一个图元。顺序与实例管线一致，透明叠加仍遵循图层顺序。
@group(1) @binding(0) var<storage, read> pieces: array<vec2f>;

@vertex fn batch_vs(@builtin(vertex_index) index: u32) -> Vertex {
    let i = (index / 6u) * 9u;
    return project(index % 6u, vec4f(pieces[i], pieces[i+1u]), vec4f(pieces[i+2u], pieces[i+3u]),
                   vec4f(pieces[i+4u], pieces[i+5u]), vec4f(pieces[i+6u], pieces[i+7u]), pieces[i+8u]);
}

// 保留普通白板和无法在顶点阶段使用存储缓冲区的设备所需的实例入口。
@vertex fn vs(@builtin(vertex_index) index: u32,
              @location(0) origin_dx: vec4f, @location(1) dy_uv: vec4f,
              @location(2) size_page_alpha: vec4f, @location(3) clip: vec4f,
              @location(4) options: vec2f) -> Vertex {
    return project(index, origin_dx, dy_uv, size_page_alpha, clip, options);
}

// 两种顶点来源共用投影与像素覆盖计算，缩略图的填充、边框及线条均无须近似。
fn project(index: u32, origin_dx: vec4f, dy_uv: vec4f, size_page_alpha: vec4f,
           clip: vec4f, options: vec2f) -> Vertex {
    let uv = array<vec2f, 6>(vec2f(0,0),vec2f(1,0),vec2f(0,1),
                            vec2f(0,1),vec2f(1,0),vec2f(1,1))[index];
    // -2 表示缩略图的纯色矩形，轮廓以屏幕像素为单位。保留半像素边缘供覆盖率计算。
    if size_page_alpha.z < -1.5 {
        let size = origin_dx.zw * camera.zoom * camera.scale;
        let pad = (size_page_alpha.x * camera.scale + 1.0) * 0.5;
        let local = uv * (size + 2.0 * pad) - pad;
        let pos = origin_dx.xy + local / (camera.zoom * camera.scale);
        let screen = (pos * camera.zoom + camera.pan) / camera.size;
        var rect: Vertex;
        rect.position = vec4f(screen * vec2f(2,-2) + vec2f(-1,1),0,1);
        rect.texel = local;
        rect.world = size;
        rect.tile = dy_uv;
        rect.style = vec4f(-2.0, size_page_alpha.x * camera.scale * 0.5, 0.0, 0.0);
        rect.clip = clip;
        return rect;
    }
    // 负页号表示向量线段。按屏幕像素扩大半个抗锯齿区域，避免全景时细线消失。
    if size_page_alpha.z < 0.0 {
        let factor = camera.zoom * camera.scale;
        let len = max(length(origin_dx.zw), 0.00001);
        let tangent = origin_dx.zw / len;
        let normal = vec2f(-tangent.y, tangent.x);
        let radius = dy_uv.x * factor * 0.5;
        let local = vec2f(mix(-0.5, len * factor + 0.5, uv.x), (uv.y * 2.0 - 1.0) * (radius + 0.5));
        let pos = origin_dx.xy + (tangent * local.x + normal * local.y) / factor;
        let screen = (pos * camera.zoom + camera.pan) / camera.size;
        var line: Vertex;
        line.position = vec4f(screen * vec2f(2,-2) + vec2f(-1,1),0,1);
        line.texel = local;
        line.world = pos;
        line.tile = vec4f(radius, len * factor, dy_uv.zw * factor);
        line.style = vec4f(-1.0, dy_uv.y * factor, 0.0, 0.0);
        line.clip = clip;
        return line;
    }
    let world = origin_dx.xy + origin_dx.zw * uv.x + dy_uv.xy * uv.y;
    let screen = (world * camera.zoom + camera.pan) / camera.size;
    var out: Vertex;
    out.position = vec4f(screen * vec2f(2,-2) + vec2f(-1,1),0,1);
    out.texel = dy_uv.zw + uv * size_page_alpha.xy;
    out.world = world;
    out.tile = vec4f(dy_uv.zw + 0.5, dy_uv.zw + size_page_alpha.xy - 0.5);
    out.style = vec4f(size_page_alpha.zw, options);
    // 带多级纹理的实例按投影像素尺寸选取相邻两级，避免全景时出现闪烁和锯齿。
    if options.x > 1.0 {
        let pixels = max(vec2f(0.01), vec2f(length(origin_dx.zw),length(dy_uv.xy)) * camera.zoom * camera.scale);
        let shrink = size_page_alpha.xy / pixels;
        out.style.z = 1.0 + clamp(log2(max(shrink.x, shrink.y)) - 0.85, 0.0, 3.0);
    }
    out.clip = clip;
    return out;
}

@fragment fn fs(v: Vertex) -> @location(0) vec4f {
    if v.style.x < -1.5 {
        let edge = min(v.texel, v.world - v.texel);
        let outer = clamp(edge + v.style.y + 0.5, vec2f(0), vec2f(1));
        let inner = clamp(edge - v.style.y + 0.5, vec2f(0), vec2f(1));
        let fill = inner.x * inner.y;
        let a = v.tile.a * fill;
        let b = v.clip.a * (outer.x * outer.y - fill);
        return vec4f(v.tile.rgb * a + v.clip.rgb * b, a + b);
    }
    // 连续路径的每段携带累计弧长，虚线不会在折点或曲线细分处从头开始。
    if v.style.x < 0.0 {
        let p = v.texel;
        let radius = v.tile.x;
        let across = min(2.0 * radius, clamp(radius + 0.5 - abs(p.y), 0.0, 1.0));
        var along = clamp(min(p.x, v.tile.y - p.x) + 0.5, 0.0, 1.0);
        let period = v.tile.z + v.tile.w;
        if period > 0.0 {
            let t = (p.x + v.style.y) % period;
            along *= clamp(min(t, v.tile.z - t) + 0.5, 0.0, 1.0);
        }
        let a = across * along * v.clip.a;
        return vec4f(v.clip.rgb * a, a);
    }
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
    return textureSampleLevel(atlas, linear_sampler, uv, i32(v.style.x), max(0.0, v.style.z - 1.0)) * alpha;
}

// 局部更新先在裁剪矩形内覆盖透明色。使用独立的无混合管线，避免透明源色保留旧像素。
@vertex fn erase_vs(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    let position = array<vec2f, 3>(vec2f(-1, -1), vec2f(3, -1), vec2f(-1, 3))[index];
    return vec4f(position, 0, 1);
}
@fragment fn erase_fs() -> @location(0) vec4f {
    return vec4f(0);
}
