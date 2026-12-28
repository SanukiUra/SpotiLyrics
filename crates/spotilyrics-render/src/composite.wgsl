@group(0) @binding(0) var layers:texture_2d<f32>;
@group(0) @binding(1) var smp:sampler;
@group(0) @binding(2) var backdrop:texture_2d<f32>;
@group(0) @binding(3) var ink:texture_2d<f32>;
struct Out{
    @builtin(position) pos:vec4f,
    @location(0) uv:vec2f,
    @location(1) @interpolate(flat) clip:vec4f,
    @location(2) @interpolate(flat) settings:vec4f,
    @location(3) @interpolate(flat) origin_colors:vec4f,
}
@vertex fn vs(@builtin(vertex_index) id:u32,@location(0) rect:vec4f,@location(1) tex:vec4f,
             @location(2) clip:vec4f,@location(3) settings:vec4f,@location(4) origin_colors:vec4f)->Out{
    let q=vec2f(f32(id&1u),f32(id>>1u));
    return Out(vec4f(rect.xy+q*rect.zw,0.,1.),tex.xy+tex.zw*q,clip,settings,origin_colors);
}
@fragment fn compose(i:Out)->@location(0) vec4f{
    if any(i.pos.xy<i.clip.xy)||any(i.pos.xy>=i.clip.zw){discard;}
    let band=vec2f(i.pos.y-i.clip.y,i.clip.w-i.pos.y)/max(vec2f(.001),i.settings.xy);
    let vignette=clamp(min(band.x,band.y),0.,1.);
    var coverage:vec4f;
    if i.settings.w>0.5 {
        coverage=textureSampleLevel(layers,smp,i.uv,0.);
    } else {
        coverage=textureSampleLevel(ink,smp,i.uv,0.);
    }
    let mask=coverage*vignette;
    if i.settings.z>0.5 {
        // Apply saturated PlusLighter to the covered fraction of a pixel.
        // Adding fractional white and clipping afterwards makes a partial
        // edge fully white on light artwork, destroying glyph antialiasing.
        // C + A * min(ink,1-C) = mix(C,min(1,C+ink),A)
        let dst=textureLoad(backdrop,vec2i(i.pos.xy-i.origin_colors.xy),0).rgb;
        let headroom=max(vec3f(0.),1.-dst-mask.g);
        return vec4f(min(vec3f(mask.r),headroom*mask.a)+mask.g,0.);
    }
    let fill=unpack4x8unorm(u32(i.origin_colors.z)).bgr;
    let line=unpack4x8unorm(u32(i.origin_colors.w)).bgr;
    let outside=max(0.,mask.b-mask.a);
    return vec4f(fill*(mask.r+mask.g)+line*outside,mask.r+outside);
}
