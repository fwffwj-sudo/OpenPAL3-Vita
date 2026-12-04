uniform sampler2D texSampler : TEXUNIT0;
uniform float4 uvXform;

float4 main(float2 texcoord : TEXCOORD0) : COLOR {
    return tex2D(texSampler, texcoord * uvXform.xy + uvXform.zw);
}
