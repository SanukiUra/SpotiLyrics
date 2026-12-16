// Keep extended (including negative) components until all PlusLighter layers
// have been composited. Convert to linear only for an sRGB swapchain.
@group(0) @binding(0) var canvas:texture_2d<f32>;
@vertex fn vs(@builtin(vertex_index) id:u32)->@builtin(position) vec4f {
    return vec4f(vec2f(f32(id&1u), f32(id>>1u))*2.-1.,0.,1.);
}
@fragment fn present(@builtin(position) pos:vec4f)->@location(0) vec4f{
    let c=textureLoad(canvas,vec2i(pos.xy),0);
    // The white emphasis glow is accumulated additively. On transparent
    // windows it needs coverage of its own, including beyond the glyph.
    // Preserve premultiplied RGB <= alpha for every desktop compositor.
    let a=clamp(max(c.a,max(c.r,max(c.g,c.b))),0.,1.);
    let rgb=select(c.rgb,c.rgb/max(.0001,a),STRAIGHT_ALPHA);
    let v=clamp(rgb,vec3f(0.),vec3f(1.));
    if SURFACE_SRGB {
        return vec4f(select(pow((v+.055)/1.055,vec3f(2.4)),v/12.92,v<=vec3f(.04045)),a);
    }
    return vec4f(v,a);
}
