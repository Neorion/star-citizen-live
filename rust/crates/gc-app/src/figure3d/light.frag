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
        color_out = vec4(color * rim * 0.28, rim * 0.2);
        return;
    }
    float id = a.w - 1.0;
    bool lit = id > 63.5;
    if (lit) id -= 64.0;
    bool glass = id > 31.5, dark = !glass && id > 15.5;
    vec3 n = a.xyz, v = normalize(vec3(0, 0, 3.6) - p), c = lit ? lit_color : color;
    vec3 key = normalize(vec3(-0.6, 0.75, 0.55)), back = normalize(vec3(0.9, 0.35, -0.35));
    vec3 h1 = normalize(key + v);
    float o = open_sky(p, n);
    float d = max(dot(n, key), 0.0), b = max(dot(n, back), 0.0);
    float f = pow(1.0 - max(dot(n, v), 0.0), 3.0), shine = pow(max(dot(n, h1), 0.0), 26.0);
    // From deep shade to the accent to nearly white.
    float sum = 0.02 + 0.72 * d * d * o + 0.09 * (n.y * 0.5 + 0.5) * o + 0.60 * b * o + 0.55 * f;
    if (dark) sum *= 0.50;
    vec3 x = c * sum + mix(c, vec3(1.0), 0.55) * shine * o * (dark ? 0.10 : 0.60);
    if (glass) {
        x = c * 0.05 + mix(c, vec3(1.0), 0.7)
            * (pow(max(dot(n, h1), 0.0), 60.0) * 1.1 + f * 0.7 + 0.16 * smoothstep(0.0, 0.7, n.y));
    }
    if (lit) x = x * 1.3 + c * 0.12;
    // Fine lines, like a projected picture, and a slow fade towards the feet.
    x *= 0.80 + 0.20 * (0.5 + 0.5 * sin(gl_FragCoord.y * 1.5708));
    x *= mix(0.62, 1.0, smoothstep(-0.95, -0.35, p.y));
    x += c * (e * (dark ? 0.04 : 0.09) * (0.3 + 0.7 * o) + rim * 0.22);
    color_out = vec4(x, 0.94);
}
