// The picture with its glow, over what the window already shows.
in vec2 uv;
out vec4 color_out;
uniform sampler2D lit, glow;
void main() {
    vec4 x = texture(lit, uv);
    vec3 b = texture(glow, uv).rgb;
    color_out = vec4(min(x.rgb + b * b * 0.7 + b * 0.13, vec3(1.0)), x.a);
}
