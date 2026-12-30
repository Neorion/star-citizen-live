// Writes where each point is and which way it faces. Fine detail (cloth weave,
// panel seams, vents) is pressed into the direction only, not the shape.
in vec3 place, own, own_normal;
uniform float id;
uniform mat3 turn;
layout(location = 0) out vec4 out_normal;
layout(location = 1) out vec4 out_place;

float random(vec2 p) {
    return fract(sin(dot(p, vec2(127.1, 311.7))) * 43758.5453);
}

// A line of width w at each edge of a cell, 0 on it and 1 away from it.
float seam(vec2 f, vec2 size, float w) {
    vec2 d = min(f, 1.0 - f) * size;
    return smoothstep(0.0, w, min(d.x, d.y));
}

// How high the surface stands at this point, about 0 to 1.
float height(vec3 p, vec3 n, float cloth) {
    vec3 a = abs(n);
    // Flat coordinates on the side this point faces.
    vec2 q = a.z >= a.x && a.z >= a.y ? p.xy : a.x >= a.y ? p.zy : p.xz;
    if (cloth > 0.5) {
        // A padded suit: diamond quilting over a fine rib.
        vec2 r = mat2(0.7071, 0.7071, -0.7071, 0.7071) * q / 0.034;
        vec2 f = abs(fract(r) - 0.5);
        return 1.1 * smoothstep(0.5, 0.36, max(f.x, f.y)) + 0.12 * sin(q.y * 900.0);
    }
    // A few large plates per side, cut by thin seams that don't line up.
    vec2 size = vec2(0.21, 0.125);
    float row = floor(q.y / size.y + 0.3);
    vec2 g = vec2(q.x / size.x + random(vec2(row, 3.0)), q.y / size.y + 0.3);
    vec2 cell = floor(g), f = fract(g);
    float kind = random(cell + 11.0);
    vec2 m = f * size;
    // One corner of each seam is cut off, as on a panel.
    float slope = (kind > 0.5 ? m.x : size.x - m.x) + m.y;
    float h = seam(f, size, 0.0016) * smoothstep(0.0, 0.0016, abs(slope - 0.045));
    vec2 k = (f - vec2(0.30, 0.34)) / vec2(0.38, 0.30);
    bool within = k.x > 0.0 && k.y > 0.0 && k.x < 1.0 && k.y < 1.0;
    if (kind > 0.72 && within) {
        h -= 0.8 * smoothstep(-0.2, 0.4, sin(m.y * 900.0));
    } else if (kind > 0.40 && within) {
        h -= 0.6 * (1.0 - seam(k, size * 0.34, 0.0016));
    }
    return h;
}

void main() {
    float part = id > 63.5 ? id - 64.0 : id;
    float cloth = part > 16.5 && part < 31.5 ? 1.0 : 0.0;
    vec3 n = normalize(own_normal);
    // Glass and bare skin stay smooth.
    if (part < 31.5 && abs(part - 28.0) > 0.5) {
        const float e = 0.0009;
        vec3 u = normalize(cross(n, abs(n.y) < 0.9 ? vec3(0.0, 1.0, 0.0) : vec3(1.0, 0.0, 0.0)));
        vec3 v = cross(n, u);
        float du = height(own + u * e, n, cloth) - height(own - u * e, n, cloth);
        float dv = height(own + v * e, n, cloth) - height(own - v * e, n, cloth);
        float deep = cloth > 0.5 ? 0.55 : 0.30;
        n = normalize(n - (u * du + v * dv) * deep);
    }
    n = turn * n;
    if (n.z < -0.15) n = -n;
    out_normal = vec4(n, id);
    out_place = vec4(place, 1.0);
}
