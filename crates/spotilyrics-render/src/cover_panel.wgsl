// Center-crop the original cover. The atlas also contains unrelated artwork,
// so clamp the filter footprint to the 768-square before sampling.
struct Vertex {
    @builtin(position) position: vec4f,
    @location(0) uv: vec2f,
}
@vertex fn vs(@builtin(vertex_index) id:u32) -> Vertex {
    let uv=vec2f(f32(id&1u),f32(id>>1u));
    return Vertex(vec4f(uv*vec2f(2.,-2.)+vec2f(-1.,1.),0.,1.),uv);
}
@group(0) @binding(0) var picture:texture_2d<f32>;
@group(0) @binding(1) var bilinear:sampler;
@group(0) @binding(2) var<uniform> frame:vec4f; // physical size, corner radius, opacity

@fragment fn crop(v:Vertex) -> @location(0) vec4f {
    let ratio=frame.xy/max(frame.x,frame.y);
    let uv=(v.uv-.5)*ratio+.5;
    let step=abs(dpdx(uv.x))*768.;
    let mip=clamp(log2(max(1.,step)),0.,6.);
    let edge=.5*exp2(ceil(mip))/768.;
    let color=textureSampleLevel(picture,bilinear,clamp(uv,vec2f(edge),vec2f(1.-edge))*.75,mip);
    return vec4f(color.rgb,1.);
}
@fragment fn panel(v:Vertex) -> @location(0) vec4f {
    let q=abs(v.position.xy-frame.xy*.5)-frame.xy*.5+frame.z;
    let d=length(max(q,vec2f(0.)))+min(max(q.x,q.y),0.)-frame.z;
    let a=clamp(.5-d,0.,1.)*frame.w;
    // Only the backdrop is tinted. White text is composited afterwards.
    let rgb=textureSampleLevel(picture,bilinear,v.uv,0.).rgb;
    return vec4f((rgb*.60+vec3f(.018,.018,.027))*a,a);
}
