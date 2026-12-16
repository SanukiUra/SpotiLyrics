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
}
@vertex fn vs(@builtin(vertex_index) id:u32,@location(0) rect:vec4f,
     @location(1) tex:vec4f,@location(2) distances:vec4f,@location(3) strengths:vec2f,
     @location(4) clip:vec4f,@location(5) color:f32)->Out{
    let q=vec2f(f32(id&1u),f32(id>>1u));
    return Out(vec4f(rect.xy+q*rect.zw,0.,1.),tex.xy+tex.zw*q,
        vec4f(mix(distances.x,distances.y,q.x),distances.zw,color),strengths,clip);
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
    let value=(a+b+c+d)*0.25;
    return select(vec4f(1.,1.,1.,value.r),value,i.effect.w>0.5);
}
@fragment fn ink(i:Out)->@location(0) vec4f{
    let c=coverage(i);
    let half_width=max(0.5,i.effect.y);
    let fill=smoothstep(-half_width,half_width,i.effect.x);
    let opacity=mix(i.strengths.x,i.strengths.y,fill);
    return vec4f(opacity*c.a,c.a*i.effect.z,0.,c.a);
}
@fragment fn controls(i:Out)->@location(0) vec4f{
    let c=coverage(i);
    return vec4f(c.rgb,c.a*i.strengths.x);
}
