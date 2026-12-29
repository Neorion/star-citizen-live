in vec2 uv;
out vec4 color_out;
uniform sampler2D from;
uniform vec2 step_by;
void main() {
    vec3 s = vec3(0.0);
    float w = 0.0;
    for (int i = -9; i <= 9; i++) {
        float k = exp(-float(i * i) / 32.0);
        s += k * texture(from, uv + step_by * float(i)).rgb;
        w += k;
    }
    color_out = vec4(s / w, 1.0);
}
