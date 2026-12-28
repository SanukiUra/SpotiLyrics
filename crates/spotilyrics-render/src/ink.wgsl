// Each glyph is an intact, oversampled bitmap. The interpolated signed
// distance is in logical reading order, independent of screen X or wrapping.
@group(0) @binding(0) var glyphs:texture_2d<f32>;
@group(0) @binding(1) var linear_sampler:sampler;
struct Out{
    @builtin(position) pos:vec4f,
    @location(0) uv:vec2f,
    @location(1) effect:vec4f,
    @location(2) @interpolate(flat) strengths:vec2f,
    @location(3) @interpolate(flat) clip:vec4f,
    @location(4) @interpolate(flat) colors:vec2f,
}
@vertex fn vs(@builtin(vertex_index) id:u32,@location(0) rect:vec4f,
     @location(1) tex:vec4f,@location(2) distances:vec4f,@location(3) strengths:vec2f,
     @location(4) clip:vec4f,@location(5) style:vec3f)->Out{
    let q=vec2f(f32(id&1u),f32(id>>1u));
    return Out(vec4f(rect.xy+q*rect.zw,0.,1.),tex.xy+tex.zw*q,
        vec4f(mix(distances.x,distances.y,q.x),distances.zw,style.x),strengths,clip,style.yz);
}
fn coverage(i:Out)->vec4f{
    // Area integration in device space. Four samples integrate the 2x
    // Swash coverage grid at quarter-pixel centers, including arbitrary
    // fractional offsets from the scroll spring, glyph lift and scaling.
    let dx=dpdx(i.uv)*0.25;
    let dy=dpdy(i.uv)*0.25;
    if any(i.pos.xy<i.clip.xy) || any(i.pos.xy>=i.clip.zw){discard;}
    let a=textureSampleLevel(glyphs,linear_sampler,i.uv-dx-dy,0.);
    let b=textureSampleLevel(glyphs,linear_sampler,i.uv+dx-dy,0.);
    let c=textureSampleLevel(glyphs,linear_sampler,i.uv-dx+dy,0.);
    let d=textureSampleLevel(glyphs,linear_sampler,i.uv+dx+dy,0.);
    return (a+b+c+d)*0.25;
}
@fragment fn ink(i:Out)->@location(0) vec4f{
    let c=coverage(i);
    let glyph=select(c.r,c.a,i.effect.w>0.5);
    let outer=select(c.g,0.,i.effect.w>0.5);
    let half_width=max(0.5,i.effect.y);
    let fill=smoothstep(-half_width,half_width,i.effect.x);
    let opacity=mix(i.strengths.x,i.strengths.y,fill);
    // Max blend merges all fill masks before the outline is subtracted.
    // A neighbouring glyph or combining mark can never paint over the fill.
    return vec4f(opacity*glyph,glyph*i.effect.z,outer,glyph);
}
@fragment fn controls(i:Out)->@location(0) vec4f{
    let c=coverage(i);
    if i.effect.w>0.5 { return vec4f(c.rgb,c.a*i.strengths.x); }
    let fill=unpack4x8unorm(u32(i.colors.x)).bgr;
    let stroke=unpack4x8unorm(u32(i.colors.y)).bgr;
    let alpha=max(c.r,c.g);
    let rgb=mix(stroke,fill,c.r/max(alpha,.0001));
    return vec4f(rgb,alpha*i.strengths.x);
}
