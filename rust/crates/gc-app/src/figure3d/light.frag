// Lights the figure as a hologram: soft shadows, bright rims and edges.
// The alpha it writes is how much of the window behind is covered.
in vec2 uv;
out vec4 color_out;
uniform sampler2D normals, places;
uniform vec2 px;
uniform vec3 color, lit_color;

// 1 on creases and where two parts meet; `rim` is 1 on the outline.
float edges(vec4 a, vec3 p, out float rim) {
    float e = 0.0;
    rim = 0.0;
    for (int k = 0; k < 4; k++) {
        vec2 d = (k == 0 ? vec2(1, 0) : k == 1 ? vec2(0, 1) : k == 2 ? vec2(1, 1) : vec2(1, -1)) * px;
        vec4 l = texture(normals, uv - d), h = texture(normals, uv + d);
        float pl = texture(places, uv - d).z, ph = texture(places, uv + d).z;
        if ((l.w < 0.5) != (h.w < 0.5)) {
            rim = 1.0;
        } else if (a.w > 0.5 && l.w > 0.5 && h.w > 0.5) {
            e = max(e, smoothstep(0.22, 0.75, length(l.xyz - h.xyz)));
            if (l.w != h.w) e = max(e, 0.8);
            e = max(e, smoothstep(0.012, 0.03, abs(pl + ph - 2.0 * p.z)));
        }
    }
    return e;
}

// How open a point is: 0 deep in a gap, 1 in the open.
float open_sky(vec3 p, vec3 n) {
    float s = 0.0;
    float turn = fract(sin(dot(gl_FragCoord.xy, vec2(12.9, 78.2))) * 43758.0) * 6.28;
    for (int i = 0; i < 24; i++) {
        float a = float(i) * 2.399 + turn, r = (float(i) + 0.5) / 24.0;
        vec4 t = texture(places, uv + vec2(cos(a), sin(a)) * r * 0.07 * vec2(px.x / px.y, 1.0));
        if (t.w < 0.5) continue;
        vec3 d = t.xyz - p;
        float len = length(d);
        s += max(0.0, dot(n, d / max(len, 1e-4)) - 0.12) * (1.0 - smoothstep(0.02, 0.22, len));
    }
    return clamp(1.0 - s / 24.0 * 2.6, 0.0, 1.0);
}

void main() {
    vec4 a = texture(normals, uv);
    vec3 p = texture(places, uv).xyz;
    float rim;
    float e = edges(a, p, rim);
    if (a.w < 0.5) {
        color_out = vec4(color * rim * 0.75, rim * 0.5);
        return;
    }
    float id = a.w - 1.0;
    bool lit = id > 63.5;
    if (lit) id -= 64.0;
    bool glass = id > 31.5, dark = !glass && id > 15.5;
    vec3 n = a.xyz, v = normalize(vec3(0, 0, 3.6) - p), c = lit ? lit_color : color;
    vec3 key = normalize(vec3(-0.55, 0.8, 0.7)), half_way = normalize(key + v);
    float o = open_sky(p, n), d = max(dot(n, key), 0.0), f = pow(1.0 - max(dot(n, v), 0.0), 2.2);
    vec3 x = c * (0.045 + 0.30 * d * o + 0.16 * (n.y * 0.5 + 0.5) * o + 0.75 * f);
    if (dark) x *= 0.42;
    if (glass) {
        x = c * 0.10 + mix(c, vec3(1.0), 0.75)
            * (pow(max(dot(n, half_way), 0.0), 40.0) * 1.1 + f * 0.9 + 0.18 * smoothstep(-0.2, 0.5, n.y));
    }
    if (lit) x = x * 1.25 + c * 0.10;
    x *= 0.88 + 0.12 * (0.5 + 0.5 * sin(gl_FragCoord.y * 1.05));
    x += c * e * 0.62 * (dark ? 0.35 : 1.0) + c * rim * 0.7;
    color_out = vec4(x, 0.93);
}
