// Places the figure: turned, seen from 3.6 units away.
layout(location = 0) in vec3 pos;
layout(location = 1) in vec3 nor;
uniform mat3 turn;
uniform vec2 zoom;
uniform float bulk, forward;
out vec3 normal, place;
void main() {
    vec3 q = turn * (pos + nor * bulk + vec3(0.0, 0.0, forward));
    normal = turn * nor;
    place = q;
    float d = 3.6 - q.z;
    gl_Position = vec4(q.xy * zoom, ((d - 1.8) / 3.6 * 2.0 - 1.0) * d, d);
}
