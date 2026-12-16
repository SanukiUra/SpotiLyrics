// Exact 2×2 box integration at the shared texel corner.
@group(0) @binding(0) var pixels:texture_2d<f32>;
@group(0) @binding(1) var bilinear:sampler;
@vertex fn vs(@builtin(vertex_index) id:u32)->@builtin(position) vec4f {
    return vec4f(vec2f(f32(id&1u),f32(id>>1u))*2.-1.,0.,1.);
}
@fragment fn downsample(@builtin(position) pos:vec4f)->@location(0) vec4f {
    return textureSampleLevel(pixels,bilinear,2.*pos.xy/vec2f(textureDimensions(pixels)),0.);
}
