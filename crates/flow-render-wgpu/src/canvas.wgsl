struct Camera {
    pan: vec2f, screen: vec2f,
    zoom: f32, selected: u32, segments: u32, scale: f32,
}
struct Style {
    background: u32, minor: u32, major: u32, selected: u32,
    spacing: f32, every: u32, srgb: u32, shadow: u32,
}
struct Card { bounds: vec4f, colors: vec4u, radius: f32, overview: u32, pad: vec2u }
struct Curve { a: vec2f, b: vec2f, c: vec2f, d: vec2f, color: u32, width: f32, pad: vec2u }
struct Piece {
    slot: u32, kind: u32, xy: vec2f,
    size: f32, glyph: u32, color: u32, min_zoom: f32,
    extent: vec2f, native_origin: vec2f, radii: vec4f, uv: vec4f, clip: vec4f,
}

@group(0) @binding(0) var<uniform> camera: Camera;
@group(0) @binding(1) var<uniform> style: Style;
@group(0) @binding(2) var<storage, read> cards: array<Card>;
@group(0) @binding(3) var<storage, read> curves: array<Curve>;
@group(0) @binding(4) var<storage, read> pieces: array<Piece>;
@group(0) @binding(5) var atlas: texture_2d<f32>;
@group(0) @binding(6) var glyph_sampler: sampler;

fn color(packed: u32) -> vec4f {
    return output_color(unpack4x8unorm(packed));
}

fn output_color(c: vec4f) -> vec4f {
    if style.srgb != 0u {
        return vec4f(select(c.rgb/12.92, pow((c.rgb+0.055)/1.055, vec3f(2.4)), c.rgb>vec3f(0.04045)), c.a);
    }
    return c;
}

fn project(p: vec2f) -> vec4f {
    return vec4f(p / camera.screen * vec2f(2,-2) + vec2f(-1,1), 0, 1);
}

@vertex fn grid_vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    return vec4f(array(vec2f(-1,-1), vec2f(3,-1), vec2f(-1,3))[i], 0, 1);
}

fn lines(p: vec2f, period: f32) -> f32 {
    let d = abs(fract(p / period + 0.5) - 0.5) * period;
    return select(0.,1.,min(d.x,d.y)<0.5);
}

@fragment fn grid_fs(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let step = max(style.spacing*camera.zoom, 0.01);
    let spacing = step * exp2(max(0.,ceil(log2(18./step))));
    let p = pos.xy / camera.scale - camera.pan - 0.5;
    let base = mix(color(style.background), color(style.minor), lines(p,spacing));
    return mix(base,color(style.major),lines(p,spacing*f32(max(style.every,1u))));
}

struct LineVertex {
    @builtin(position) position: vec4f,
    @location(0) ink: vec4f,
    @location(1) side: f32,
    @location(2) radius: f32,
}

fn safe_unit(d: vec2f) -> vec2f {
    return d * inverseSqrt(max(dot(d,d), 0.000001));
}

const UNIT = array(vec2f(0,0),vec2f(1,0),vec2f(0,1),vec2f(0,1),vec2f(1,0),vec2f(1,1));

@vertex fn edge_vs(@builtin(instance_index) i: u32, @builtin(vertex_index) v: u32) -> LineVertex {
    let e = curves[i];
    let z = camera.zoom;
    let line_end = camera.segments * 6u;
    var out: LineVertex;
    let low = min(min(e.a,e.b),min(e.c,e.d))*z+camera.pan;
    let high = max(max(e.a,e.b),max(e.c,e.d))*z+camera.pan;
    if any(high < vec2f(-20.)) || any(low > camera.screen+20.) {
        out.position = vec4f(-2.,-2.,0.,1.);
        return out;
    }
    out.ink = color(e.color);
    if v >= line_end {
        let u = safe_unit(e.d - e.c);
        let corner = array(vec2f(0,0),vec2f(-1,0.46),vec2f(-1,-0.46))[v-line_end];
        let p = e.d*z+camera.pan - u*max(2.,4.*z);
        out.position = project(p + (u*corner.x + vec2f(-u.y,u.x)*corner.y)*clamp(z*10.,5.,15.));
        out.radius = 2.;
        return out;
    }
    let corner = UNIT[v % 6u];
    let t = (f32(v/6u) + corner.x)/f32(camera.segments);
    var p: vec2f;
    var tangent: vec2f;
    if camera.segments == 1u {
        p = mix(e.a,e.d,t);
        tangent = e.d-e.a;
    } else {
        let a = mix(e.a,e.b,t);
        let b = mix(e.b,e.c,t);
        let c = mix(e.c,e.d,t);
        let p0 = mix(a,b,t);
        let p1 = mix(b,c,t);
        p = mix(p0,p1,t);
        tangent = p1-p0;
    }
    let normal = safe_unit(vec2f(-tangent.y,tangent.x));
    out.radius = max(0.48,e.width*z*0.5);
    out.side = (2.*corner.y-1.)*(out.radius+0.65/camera.scale);
    out.position = project(camera.pan+p*z+normal*out.side);
    return out;
}

@fragment fn edge_fs(in: LineVertex) -> @location(0) vec4f {
    return vec4f(in.ink.rgb, in.ink.a*clamp(0.5+(in.radius-abs(in.side))*camera.scale,0.,1.));
}

struct NodeVertex {
    @builtin(position) position: vec4f,
    @location(0) local: vec2f,
    @location(1) extent: vec2f,
    @location(2) @interpolate(flat) colors: vec4u,
    @location(3) @interpolate(flat) kind: u32,
    @location(4) @interpolate(flat) selected: u32,
    @location(5) radius: f32,
    @location(6) @interpolate(flat) corners: vec4f,
    @location(7) @interpolate(flat) tile: vec4f,
}

@vertex fn node_vs(@builtin(vertex_index) v: u32, @builtin(instance_index) i: u32) -> NodeVertex {
    let z = camera.zoom;
    var part: Piece;
    if z < 0.18 { part.slot = i; } else { part = pieces[i]; }
    var out: NodeVertex;
    let uv = UNIT[v];
    if z < part.min_zoom {
        out.position = vec4f(-2.,-2.,0.,1.);
        return out;
    }
    if part.kind == 4u || part.kind == 5u || part.kind == 13u {
        let e = curves[part.slot];
        // 三次贝塞尔曲线在 t = 0.5 处的坐标，随控制点一起变化。
        let anchor = (e.a+3.*e.b+3.*e.c+e.d)*(z/8.)+camera.pan;
        out.colors.x = part.color;
        if part.kind == 4u {
            out.kind = 4u;
            out.extent = part.xy*z;
            out.local = (uv-0.5)*out.extent;
            out.position = project(anchor+out.local);
        } else if part.kind == 13u {
            out.kind = 7u;
            out.tile = part.uv;
            out.extent = part.extent*z;
            out.local = uv*out.extent;
            out.position = project(anchor+part.xy*z+out.local);
        } else {
            out.kind = 1u;
            out.local = vec2f(f32(part.glyph%16u),f32(part.glyph/16u))*48.+uv*47.+0.5;
            out.position = project(anchor+(part.xy+(uv-0.5)*part.size)*z);
        }
        return out;
    }
    let card = cards[part.slot];
    let center = card.bounds.xy*z + camera.pan;
    let extent = card.bounds.zw*z;
    if any(center+extent < vec2f(-12.)) || any(center > camera.screen+12.) {
        out.position = vec4f(-2.,-2.,0.,1.);
        return out;
    }
    out.kind = part.kind;
    out.colors = card.colors;
    out.selected = u32(part.slot == camera.selected);
    if z < 0.18 { out.colors.w = card.overview; }
    if part.kind == 7u && abs(z-1.) < 0.00001 && part.size == camera.scale {
        let extent_px = part.radii.zw / camera.scale;
        let pos = clamp(part.native_origin+uv*extent_px,part.clip.xy,max(part.clip.zw,part.clip.xy));
        out.local = pos-part.native_origin;
        out.position = project(round(center*camera.scale)/camera.scale+pos);
        out.extent = extent_px;
        out.tile = part.radii;
        out.colors.x = part.color;
    } else if part.kind >= 6u && part.kind <= 12u {
        let pad = select(0.,0.6/(camera.scale*z),part.kind == 7u);
        let pos = clamp(part.xy+uv*part.extent+(2.*uv-1.)*pad, part.clip.xy, max(part.clip.zw,part.clip.xy));
        out.local = (pos-part.xy)*z;
        out.position = project(center+pos*z);
        out.extent = part.extent*z;
        out.corners = min(part.radii*z,vec4f(min(out.extent.x,out.extent.y)*0.5));
        out.colors = vec4u(part.color,part.glyph,0u,0u);
        out.radius = part.size*z;
        out.tile = part.uv;
    } else if part.kind == 14u && out.selected == 0u {
        out.position = vec4f(-2.,-2.,0.,1.);
    } else if part.kind == 0u || part.kind == 14u {
        let pad = select(8.,1., z<0.18 && out.selected==0u);
        out.extent = extent;
        out.radius = min(min(extent.x,extent.y)*0.5,clamp(card.radius*z,1.5,28.));
        out.local = uv*(extent+2.*pad)-pad;
        out.position = project(center+out.local);
    } else if part.kind == 1u {
        out.local = (vec2f(f32(part.glyph%16u),f32(part.glyph/16u))*48.+uv*47.+0.5);
        out.colors.x = part.color;
        out.position = project(center+(part.xy+(uv-0.5)*part.size)*z);
    } else {
        out.radius = clamp(part.size*z,2.2,9.);
        out.local = (uv*2.-1.)*(out.radius+1.);
        out.position = project(center+z*part.xy+out.local);
    }
    return out;
}

fn rounded(p: vec2f, half_size: vec2f, r: f32) -> f32 {
    let d = abs(p)-half_size+r;
    return length(max(d,vec2f(0.)))+min(max(d.x,d.y),0.)-r;
}

fn coverage(d: f32) -> f32 {
    return clamp(0.5-d*camera.scale,0.,1.);
}

@fragment fn node_fs(in: NodeVertex) -> @location(0) vec4f {
    let z = camera.zoom;
    let p = in.local;
    if in.kind == 4u {
        let d = rounded(p, in.extent*0.5, in.extent.y*0.5);
        let fill = color(in.colors.x);
        return vec4f(fill.rgb, fill.a*coverage(d));
    }
    if in.kind == 1u {
        let alpha = textureSampleLevel(atlas,glyph_sampler,p/vec2f(textureDimensions(atlas)),0.).r;
        let fg = color(in.colors.x);
        return vec4f(fg.rgb,fg.a*alpha);
    }
    if in.kind == 7u {
        let dims = vec2f(textureDimensions(atlas));
        let texel = in.tile.xy + p/in.extent*in.tile.zw;
        let delta = min(vec2f(1.25), in.tile.zw/(in.extent*camera.scale)*0.25);
        let lo = in.tile.xy-0.5;
        let hi = in.tile.xy+in.tile.zw+0.5;
        var mask = textureSampleLevel(atlas,glyph_sampler,texel/dims,0.);
        if any(in.tile.zw > in.extent*camera.scale*1.2) {
            let d = vec2f(delta.x,-delta.y);
            mask = (textureSampleLevel(atlas,glyph_sampler,clamp(texel-delta,lo,hi)/dims,0.)+
                    textureSampleLevel(atlas,glyph_sampler,clamp(texel+delta,lo,hi)/dims,0.)+
                    textureSampleLevel(atlas,glyph_sampler,clamp(texel-d,lo,hi)/dims,0.)+
                    textureSampleLevel(atlas,glyph_sampler,clamp(texel+d,lo,hi)/dims,0.))*0.25;
        }
        return color(in.colors.x)*output_color(mask);
    }
    if in.kind == 14u {
        let h = in.extent*0.5;
        let dist = rounded(p-h,h,in.radius);
        return vec4f(color(style.selected).rgb,0.16*coverage(dist-5.));
    }
    if in.kind >= 6u {
        let h = in.extent*0.5;
        let left = select(in.corners.x, in.corners.w, p.y>h.y);
        let right = select(in.corners.y, in.corners.z, p.y>h.y);
        let d = rounded(p-h,h,select(left,right,p.x>h.x));
        if in.kind == 6u {
            let fill = color(in.colors.x);
            let stroke = color(in.colors.y);
            let a = stroke.a*select(0.,1.-coverage(d+in.radius),in.radius>0.);
            let opacity = a+fill.a*(1.-a);
            return vec4f(mix(fill.rgb,stroke.rgb,a/max(opacity,0.00001)),opacity*coverage(d));
        }
        let image_size = in.tile.zw;
        let scale = in.extent/image_size;
        var size = in.extent;
        if in.kind == 9u { size = image_size*min(scale.x,scale.y); }
        if in.kind == 10u { size = image_size*max(scale.x,scale.y); }
        if in.kind == 11u { size = image_size; }
        if in.kind == 12u { size = image_size*min(1.,min(scale.x,scale.y)); }
        let origin = select((in.extent-size)*0.5,vec2f(0.),in.kind==11u);
        let uv = (p-origin)/size;
        if any(uv<vec2f(0.)) || any(uv>vec2f(1.)) { discard; }
        let texel = in.tile.xy+clamp(uv*image_size,vec2f(0.5),image_size-0.5);
        let sample = output_color(textureSampleLevel(atlas,glyph_sampler,texel/vec2f(textureDimensions(atlas)),0.));
        return vec4f(sample.rgb,sample.a*coverage(d));
    }
    let accent = color(in.colors.z);
    if in.kind >= 2u {
        let d = length(p)-in.radius;
        let core = select(accent, color(in.colors.x), in.kind==2u);
        return vec4f(mix(accent.rgb,core.rgb,coverage(d+clamp(2.*z,1.1,2.2))),coverage(d));
    }
    let h = in.extent*0.5;
    let d = rounded(p-h,h,in.radius);
    let selected = in.selected==1u;
    let tint = color(in.colors.w);
    if z < 0.18 {
        if all(p>=vec2f(0.)) && all(p<in.extent) { return tint; }
        return vec4f(color(style.selected).rgb,select(0.,0.16*coverage(d-5.),selected));
    }
    let border = select(color(in.colors.y),color(style.selected),selected);
    var fill = color(in.colors.x);
    if z>=0.5 && in.extent.x>=112.*z && in.extent.y>=72.*z {
        let chip = rounded(p-vec2f(30.)*z,vec2f(14.)*z,8.12*z);
        fill = mix(fill,tint,coverage(chip));
        if p.x>16.*z && p.x<in.extent.x-16.*z {
            fill = mix(fill,color(in.colors.y),coverage(abs(p.y-66.*z-0.5)-0.5));
        }
    }
    let stroke = max(z,select(0.8,1.6,selected));
    let body = mix(border,fill,coverage(d+stroke));
    let shadow = color(style.shadow);
    let soft = 0.65*shadow.a*coverage(rounded(p-h-vec2f(0.,6.),h+1.,in.radius+1.));
    let tight = 0.55*shadow.a*coverage(rounded(p-h-vec2f(0.,2.),h,in.radius));
    let shade = soft+tight*(1.-soft);
    let glow = select(0.,0.16*coverage(d-5.),selected);
    let halo_alpha = shade+glow*(1.-shade);
    let halo = vec4f(mix(border.rgb,shadow.rgb,shade/max(halo_alpha,0.00001)),halo_alpha);
    let a = coverage(d)*body.a;
    let opacity = a+halo.a*(1.-a);
    return vec4f(mix(halo.rgb,body.rgb,a/max(opacity,0.0001)),opacity);
}
