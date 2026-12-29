in vec3 normal, place;
uniform float id;
layout(location = 0) out vec4 out_normal;
layout(location = 1) out vec4 out_place;
void main() {
    vec3 n = normalize(normal);
    out_normal = vec4(n.z < -0.15 ? -n : n, id);
    out_place = vec4(place, 1.0);
}
