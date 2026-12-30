// Places the figure: turned, seen from 3.6 units away.
layout(location = 0) in vec3 pos;
layout(location = 1) in vec3 nor;
uniform mat3 turn;
uniform vec2 zoom;
uniform float bulk, forward, lift;
out vec3 place, own, own_normal;
void main() {
    vec3 q = turn * (pos + nor * bulk + vec3(0.0, 0.0, forward));
    place = q;
    own = pos;
    own_normal = nor;
    float d = 3.6 - q.z;
    gl_Position = vec4(q.x * zoom.x, q.y * zoom.y + lift * d, ((d - 1.8) / 3.6 * 2.0 - 1.0) * d, d);
}
