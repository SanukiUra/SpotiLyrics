// WGSL port of AppleMusicIosBackground.hlsl and AppleMusicMetalDelegate.
// Uniforms: seconds, artwork transition, aspect ratio, rotation rate,
// pulse, portrait UV scale, additional black scrim, extended color.
struct Frame { motion:vec4f, material:vec4f }
@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var smp: sampler;
@group(0) @binding(2) var<uniform> u:Frame;
@group(0) @binding(3) var previous:texture_2d<f32>;
struct Out{
    @builtin(position) position:vec4f,
    @location(0) uv:vec2f,
    @location(1) @interpolate(flat) layer:f32,
}
fn rotate(p:vec2f, a:f32)->vec2f{
    let c=cos(a);
    let s=sin(a);
    return vec2f(c*p.x-s*p.y,s*p.x+c*p.y);
}
fn luma(rgb:vec3f)->f32{return dot(rgb,vec3f(0.2126,0.7152,0.0722));}
fn saturate_color(c:vec3f,amount:f32)->vec3f{return mix(vec3f(luma(c)),c,amount);}
@vertex fn rotation(@builtin(vertex_index) id:u32,@builtin(instance_index) instance:u32)->Out{
    let q=vec2f(f32(id&1u),f32(id>>1u));
    var p=q*2.0-1.0;
    var uv=vec2f(q.x,1.-q.y);
    // The first quad is the backing fill exposed by rotation.
    if instance>0u{
        // Extend the quads so the analytic edge covers both sides of the
        // boundary, even when the Gaussian pass runs at reduced resolution.
        p*=1.10;
        uv=(uv-.5)*1.10+.5;
        let index=instance-1u;
        let periods=array<f32,3>(120.,70.,90.);
        let scales=array<f32,3>(1.4,0.7,0.7);
        let moves=array<vec2f,3>(vec2f(0),vec2f(-0.25,0.15),vec2f(0.7,0.7));
        let angle=u.motion.x*u.motion.w*6.28318530718;
        p=rotate(p,angle/periods[index])*scales[index]+moves[index];
        let ratio=u.motion.z;
        p*=select(vec2f(1.0/ratio,1.0),vec2f(1.0,ratio),ratio>=1.0);
        if index==2u{p=rotate(p,angle/120.0);}
        p*=u.material.x;
    }
    return Out(vec4f(p,0,1),uv,f32(instance)-1.0);
}
@fragment fn blend(i:Out)->@location(0) vec4f{
    // Measure the projected footprint *before* clamping the UVs. A small,
    // slowly rotating layer can cover dozens of source texels per pixel.
    let texel=i.uv*768.;
    let dx=dpdx(texel);
    let dy=dpdy(texel);
    let span=max(1.,max(length(dx),length(dy)));
    let lod=min(log2(span),6.);
    let inset=vec2f(min(32.,span));
    var uv=clamp(texel,inset,768.-inset)/1024.;
    var level=lod;
    if u.material.w < -1.5 {
        uv=(vec2f(772.5,.5)+i.uv*229.)/1024.;
        level=0.;
    }
    var c=mix(textureSampleLevel(previous,smp,uv,level).rgb,textureSampleLevel(src,smp,uv,level).rgb,u.motion.y);
    if u.material.w>0.0{
        let z=0.1+(sin(u.motion.x*0.5)+1.0)*0.45;
        let wave=sin(u.motion.x);
        let w=0.5+(sign(wave)*pow(abs(wave),0.75)+1.0)*0.25;
        c*=1.-(select(.35,.5,u.material.z>0.)+max(0.,i.layer)*.0075);
        c=(c-.5)*(1.+.076*z)+.5;
        c=saturate_color(c,select(2.4,2.,u.motion.z<1.)+.166*w);
    }
    let coverage=min(i.uv,1.-i.uv)/max(fwidth(i.uv),vec2f(0.00001));
    let edge=smoothstep(vec2f(-1.),vec2f(1.),coverage);
    return vec4f(c,select(edge.x*edge.y,1.,i.layer<0.));
}
@vertex fn pinch(@location(0) ends:vec4f,@location(1) uv:vec2f)->Out{
    if u.material.w < -1.5 {
        let crop=(vec2f(uv.x,1.-uv.y)-.5)*u.material.xy+.5;
        return Out(vec4f(uv*2.-1.,0,1),crop,0.);
    }
    let phase=acos(sin(u.motion.x*3.14159265/5.0))/3.14159265;
    let pos=mix(ends.xy,ends.zw,phase*phase*(3.-2.*phase));
    // The CLI mesh format stores V bottom-up.
    return Out(vec4f(pos,0,1),vec2f(uv.x,1.-uv.y)*u.material.y+(1.-u.material.y)*0.5,0.);
}
@fragment fn finish(i:Out)->@location(0) vec4f{
    let sample=textureSampleLevel(src,smp,i.uv,0.);
    var c=sample.rgb/max(sample.a,0.0001);
    if u.material.w < -1.5 {
        return vec4f(c*.75,1.);
    }
    // A spatially fixed sub-LSB dither prevents entire low-contrast regions
    // from crossing an 8-bit display threshold together as they move.
    let noise=fract(52.9829189*fract(dot(i.position.xy,vec2f(.06711056,.00583715))))-.5;
    if u.material.w>0.0{
        c=mix(c,vec3f(1.),.1)+noise/255.;
    }else{
        c=saturate_color(c,1.4);
        c=saturate_color(clamp(c,vec3f(-.752941),vec3f(1.25098)),.7);
        let scrim=select(mix(.22,1./3.,smoothstep(.55,.9,luma(c)))+u.material.z,
                         select(.12,.2,u.material.z>0.),u.material.w<0.);
        c*=1.-scrim;
        c=clamp(c+noise/255.,vec3f(.07),vec3f(.97));
    }
    if SURFACE_SRGB{c=pow(max(c,vec3f(0.)),vec3f(2.2));}
    return vec4f(c,1.);
}
