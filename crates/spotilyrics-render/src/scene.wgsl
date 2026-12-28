struct Varying{
    @builtin(position) pos:vec4f,
    @location(0) uv:vec2f,
    @location(1) @interpolate(flat) size:vec2f,
    @location(2) @interpolate(flat) style:vec4f,
    @location(3) @interpolate(flat) rgb:f32,
}
@vertex fn vs(@builtin(vertex_index) id:u32,@location(0) rect:vec4f,@location(1) metrics:vec4f,@location(2) dimensions:vec3f)->Varying{
    let size=dimensions.xy;
    // A rounded edge or a subpixel-width progress bar can cover pixels
    // whose centers lie outside the nominal rectangle.
    let corner=vec2f(f32(id&1u),f32(id>>1u));
    // Extend all four sides equally without changing the outline used for
    // signed distance. Only the artwork shadow has a non-zero sigma.
    let bleed=1.+3.*metrics.w;
    let uv=corner+(2.*corner-1.)*bleed/max(size,vec2f(.0001));
    return Varying(vec4f(rect.xy+uv*rect.zw,0.,1.),uv,size,metrics,dimensions.z);
}
@group(0) @binding(0) var atlas:texture_2d<f32>;
@group(0) @binding(1) var linear_sampler:sampler;
@group(0) @binding(2) var symbols:texture_2d<u32>;

// Interpolate a prefix integral at fractional texel boundaries. Every
// access stays in the selected cell, including its zero top/left gutter.
fn integral(base:vec2i, edge:vec2f, side:i32)->f32 {
    let at=clamp(edge,vec2f(0.),vec2f(f32(side)));
    let cell=min(vec2i(at),vec2i(side-1));
    let q=base+cell;
    let f=at-vec2f(cell);
    let a=f32(textureLoad(symbols,q,0).r);
    let b=f32(textureLoad(symbols,q+vec2i(1,0),0).r);
    let c=f32(textureLoad(symbols,q+vec2i(0,1),0).r);
    let d=f32(textureLoad(symbols,q+vec2i(1,1),0).r);
    return mix(mix(a,b,f.x),mix(c,d,f.x),f.y);
}
fn coverage(index:i32, uv:vec2f, size:vec2f)->f32 {
    let stride=i32(textureDimensions(symbols).x)/10;
    let base=vec2i(index%10,index/10)*stride;
    let side=stride-1;
    let footprint=f32(side)/size;
    let lo=uv*f32(side)-.5*footprint;
    let hi=lo+footprint;
    let top=integral(base,vec2f(hi.x,lo.y),side)-integral(base,lo,side);
    let bottom=integral(base,hi,side)-integral(base,vec2f(lo.x,hi.y),side);
    return clamp((bottom-top)/(255.*footprint.x*footprint.y),0.,1.);
}
// The full-color cover and brand use a mip prefilter and four spatial
// samples. Clamp to the deepest participating mip's texel centers.
fn artwork(uv:vec2f, size:vec2f, origin:vec2f, side:f32, limit:f32)->vec4f{
    let footprint=side/size;
    let level=clamp(log2(max(footprint.x,footprint.y)) - 1.,0.,limit);
    let inset=vec2f(.5*exp2(ceil(level)));
    let delta=.25*max(footprint-vec2f(1.),vec2f(0.));
    let p=uv*side;
    let a=clamp(p-delta,inset,side-inset);
    let b=clamp(p+delta,inset,side-inset);
    return .25*(textureSampleLevel(atlas,linear_sampler,(origin+a)/1024.,level)
        +textureSampleLevel(atlas,linear_sampler,(origin+vec2f(a.x,b.y))/1024.,level)
        +textureSampleLevel(atlas,linear_sampler,(origin+vec2f(b.x,a.y))/1024.,level)
        +textureSampleLevel(atlas,linear_sampler,(origin+b)/1024.,level));
}
@fragment fn fs(i:Varying)->@location(0) vec4f{
    let kind=i32(round(i.style.z));
    if kind>=3 && kind<23 {
        return vec4f(vec3f(1.),i.style.y*coverage(kind-3,i.uv,i.size));
    }
    var color=unpack4x8unorm(u32(i.rgb)).bgr;
    let d=abs(i.uv-.5)*i.size-i.size*.5+i.style.x;
    let distance_to_edge=length(max(d,vec2f(0.)))+min(max(d.x,d.y),0.)-i.style.x;
    if kind==2 {
        let z=max(distance_to_edge,0.)/max(i.style.w,.001);
        return vec4f(vec3f(0.),i.style.y*exp(-.5*z*z));
    }
    var alpha=i.style.y*clamp(.5-distance_to_edge,0.,1.);
    if kind==1 {
        color=artwork(i.uv,i.size,vec2f(0.),768.,6.).rgb;
    } else if kind==23 {
        let brand=artwork(i.uv,i.size,vec2f(772.,240.),96.,2.);
        // tiny-skia's RGBA is premultiplied. The player pipeline blends
        // straight alpha, so do not darken the brand's rounded corners twice.
        color=brand.rgb/max(brand.a,.0001);
        alpha*=brand.a;
    } else if kind==24 {
        color=vec3f(.112,.118,.152);
    } else if kind==25 {
        color=vec3f(.32,.83,.63);
    } else if kind==26 {
        color=vec3f(.055,.060,.076);
    } else if kind==27 {
        // Red starts at three o'clock. Hue increases clockwise in screen
        // coordinates and saturation increases radially from white.
        let p=2.*i.uv-1.;
        let hue=atan2(p.y,select(p.x,1.,all(p==vec2f(0.))))/6.28318530718;
        let rgb=clamp(abs(fract(hue+vec3f(0.,2./3.,1./3.))*6.-3.)-1.,vec3f(0.),vec3f(1.));
        color=mix(vec3f(1.),rgb,clamp(length(p),0.,1.));
    } else if kind==28 {
        color*=clamp(i.uv.x,0.,1.);
    }
    return vec4f(color,alpha);
}
