// Paired linear taps. Each pair filters two consecutive texels per sample.
// The two passes keep intermediate values in RGBA16F, including the glow channel.
struct Kernel {
    parameters: vec4f,
    pairs: array<vec4f,40>,
}
struct Kernels {
    size_and_axis: vec4f,
    table: array<Kernel,16>,
}
@group(0) @binding(0) var input_tex: texture_2d<f32>;
@group(0) @binding(1) var linear_sampler: sampler;
@group(0) @binding(2) var<uniform> bank: Kernels;
struct Varying {
    @builtin(position) pos: vec4f,
    @location(0) uv: vec2f,
    @location(1) @interpolate(flat) params: vec2f,
    @location(2) @interpolate(flat) limits: vec4f,
}
@vertex fn vs(@builtin(vertex_index) id:u32, @location(0) r:vec4f, @location(1) params:vec2f)->Varying{
    let q=vec2f(f32(id&1u),f32(id>>1u));
    let dim=bank.size_and_axis.xy;
    let uv=(r.xy+q*r.zw)/dim;
    return Varying(vec4f(uv*vec2f(2,-2)+vec2f(-1,1),0,1),uv,params,vec4f((r.xy+0.5)/dim,(r.xy+r.zw-0.5)/dim));
}
fn sample_clamp(uv:vec2f,b:vec4f)->vec4f{
    return textureSampleLevel(input_tex,linear_sampler,clamp(uv,b.xy,b.zw),0.0);
}
fn convolve(i:Varying,k:u32)->vec4f{
    var out=sample_clamp(i.uv,i.limits)*bank.table[k].parameters.x;
    let direction=bank.size_and_axis.zw;
    let count=u32(bank.table[k].parameters.y);
    for(var idx=0u; idx<count; idx+=2u){
        let ab=bank.table[k].pairs[idx/2u];
        let a=direction*ab.x;
        out+=(sample_clamp(i.uv+a,i.limits)+sample_clamp(i.uv-a,i.limits))*ab.y;
        if idx+1u<count{
            let b=direction*ab.z;
            out+=(sample_clamp(i.uv+b,i.limits)+sample_clamp(i.uv-b,i.limits))*ab.w;
        }
    }
    return out;
}
@fragment fn fs(i:Varying)->@location(0) vec4f{
    var result=convolve(i,u32(i.params.x));
    if i.params.y>=0.0 && i.params.y!=i.params.x{
        result.g=convolve(i,u32(i.params.y)).g;
    }
    return result;
}
