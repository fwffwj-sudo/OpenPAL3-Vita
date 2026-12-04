uniform float4 clipRow0;
uniform float4 clipRow1;
uniform float4 clipRow2;
uniform float4 clipRow3;

void main(
	float3 position : POSITION,
	float2 texcoord : TEXCOORD0,
	float2 texcoord2 : TEXCOORD1,
	out float2 out_texcoord : TEXCOORD0,
	out float2 out_texcoord2 : TEXCOORD1,
	out float4 gl_Position : POSITION
) {
	float4 vertex = float4(position, 1.0f);
	gl_Position = float4(dot(clipRow0, vertex), dot(clipRow1, vertex),
	                     dot(clipRow2, vertex), dot(clipRow3, vertex));
	out_texcoord = texcoord;
	out_texcoord2 = texcoord2;
}
