// Same baked light curve as lightmap_texture. Opaque surfaces never
// discard a fragment and never need destination color for blending.
uniform sampler2D texSampler: TEXUNIT0;
uniform sampler2D texSampler2: TEXUNIT1;
uniform float4 lightmapParams;
uniform float4 lightmapTint;

float4 main(float2 texcoord : TEXCOORD0, float2 texcoord2 : TEXCOORD1) : COLOR {
    float3 light = tex2D(texSampler, texcoord2).rgb;
    float3 color = tex2D(texSampler2, texcoord).rgb;
    float3 baked = light * lightmapParams.y + lightmapParams.z;
    float3 mid = saturate(baked);
    baked += mid * (1.0 - mid) * 0.42;
    float3 rgb = baked * color * lightmapTint.rgb;
    return float4(rgb * lightmapTint.a, 1.0);
}
