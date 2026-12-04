uniform sampler2D texSampler : TEXUNIT0;
uniform float modelAlpha;

float4 main(float2 texcoord : TEXCOORD0) : COLOR {
    float4 color = tex2D(texSampler, texcoord);
    if (color.a < 0.4) {
        discard;
    }
    return float4(color.rgb, modelAlpha);
}
