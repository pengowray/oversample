// The 3D spectrogram: the main view's picture as a surface, with louder
// sounds higher (src/view_3d.rs).
//
// The surface is one grid of triangles. The spectrogram is drawn to a 2D
// canvas in grey, as for the flat view, and that canvas is a texture here:
// its brightness is each point's height, and it picks the point's colour from
// the colour scheme. The source layers, annotations, the selection and the
// other marks are on a second canvas, laid over the surface. So everything the
// flat view can show (live recording, resonators, timelines) scrolls in 3D at
// the same cost, plus the two texture uploads.
//
// Plotly draws the "Open in 3D window" dialog (surface-3d.js), but it rebuilds its
// whole surface for each change, which is too slow for scrolling playback.
(function () {
    // Positions are in CSS px on the flat picture: x from the left, and up
    // from the bottom edge, which the surface turns back around. The picture is
    // wider than the view by `side` px at the left and at the right, so that the
    // surface's back edge fills the width. The same formulas are in `Floor` in
    // src/view_3d.rs: change both together.
    var SURFACE = `#version 300 es
precision highp float;
precision highp int;
uniform sampler2D uLevel;
uniform vec2 uSize;      // flat picture, CSS px
uniform vec2 uView;      // middle and width of the view on it, px
uniform vec2 uTilt;      // cos, sin
uniform float uDistance; // eye to the front edge, px
uniform float uDepth;    // length of the surface from front to back, px
uniform float uHeight;   // height of the loudest sound, px
uniform ivec2 uGrid;     // points across, points front to back
uniform float uCell;     // px between points on the flat picture
uniform float uPhase;    // how far the grid's columns are moved left, px
uniform float uTap;      // px between the pixels read for one point
uniform vec2 uData;      // start and end of the recording, px
uniform bool uSpun;      // turned by a drag (see 'turn')
uniform vec2 uSpin;      // cos and sin of that turn
uniform vec3 uPivot;     // the point that it turns around: across, along and height, px
uniform vec3 uPivotSeen; // where that point is seen: across, up and away from the eye, px

// Height of a point, 0 to 1. It comes from the loudness around the point:
// halfway between the loudest pixel and the mean of one cell. The mean alone
// flattens short calls, the maximum alone makes noise spiky.
//
// Across, every point and every pixel read is on a whole pixel (uCell, uPhase
// and uTap are whole numbers, and the picture scrolls by whole pixels). So a
// point reads the same pixels of the recording wherever it is on the screen,
// and its height stays the same while the picture scrolls.
float level(vec2 p) {
    ivec2 last = ivec2(uSize) - 1;
    float top = 0.0;
    float sum = 0.0;
    for (int j = -1; j <= 1; j++) {
        for (int i = -1; i <= 1; i++) {
            vec2 q = p + vec2(i, j) * uTap;
            ivec2 t = clamp(ivec2(floor(q.x + 0.5), uSize.y - q.y), ivec2(0), last);
            float v = texelFetch(uLevel, t, 0).r;
            top = max(top, v);
            sum += v;
        }
    }
    float v = 0.5 * top + 0.5 * sum / 9.0;
    // Squared, so background noise stays near the floor, where the frequency
    // strip's labels are, and calls stand out from it.
    return v * v;
}

// The direction away from the surface at a point.
vec3 normalAt(vec2 p) {
    float stretch = uDepth / uSize.y;
    float dx = (level(p + vec2(uCell, 0.0)) - level(p - vec2(uCell, 0.0))) * uHeight / (2.0 * uCell);
    float dy = (level(p + vec2(0.0, uCell)) - level(p - vec2(0.0, uCell))) * uHeight / (2.0 * uCell * stretch);
    return vec3(-dx, -dy, 1.0);
}

vec2 turned(vec2 v) {
    return vec2(uSpin.x * v.x - uSpin.y * v.y, uSpin.y * v.x + uSpin.x * v.y);
}

// Where a point is on the screen: px from the left, px along the surface from
// the front edge, and px above the floor.
vec4 place(vec3 at) {
    if (uSpun) {
        at -= uPivot;
        at.xy = turned(at.xy);
    }
    // Across, up and away from the eye. The same sums are in seenFrom().
    vec3 seen = vec3(at.x, at.y * uTilt.x + at.z * uTilt.y, at.y * uTilt.y - at.z * uTilt.x);
    if (uSpun) seen += uPivotSeen;
    // How many times farther from the eye than the front edge.
    float w = (uDistance + seen.z) / uDistance;
    return vec4(
        (seen.x - uView.x) * 2.0 / uView.y,
        (seen.y - uSize.y * 0.5) * 2.0 / uSize.y,
        // Nearest -1, farthest 1, for w from 0.25 to 8.
        1.0645 * w - 0.5161,
        w);
}
`;

    var VERTEX = SURFACE + `
out vec2 vFlat;
out vec3 vNormal;
out float vCut;          // 1 at the bottom of a cut face, 0 on the surface

void main() {
    // After the grid's points come the same points again at height 0, for the
    // cut faces under the edges.
    int points = uGrid.x * uGrid.y;
    bool low = gl_VertexID >= points;
    int id = low ? gl_VertexID - points : gl_VertexID;
    // Columns stay on the same moments of the recording while it scrolls, so
    // the surface moves as one piece. Those before the recording's start or
    // after its end are on its edge, so that it has a cut face there too.
    vec2 p = vec2(
        float(id % uGrid.x) * uCell - uPhase,
        float(id / uGrid.x) / float(uGrid.y - 1) * uSize.y);
    p.x = max(min(p.x, min(uSize.x, uData.y)), max(0.0, uData.x));
    float h = low ? 0.0 : level(p) * uHeight;
    vec3 normal = normalAt(p);
    // The light stays where it is while the surface turns.
    vNormal = uSpun ? vec3(turned(normal.xy), normal.z) : normal;
    vFlat = p;
    vCut = low ? 1.0 : 0.0;
    gl_Position = place(vec3(p.x, p.y * uDepth / uSize.y, h));
}`;

    // "See-through" in the 3D menu: loud low frequencies stand at the front and
    // hide what is behind them. The surface is uFront solid at the front edge
    // ("Front opacity") and gets more solid up to uClear.
    var OPACITY = `
uniform float uClear;     // end of the see-through part, 0..1 up the picture. 0: none
uniform float uFront;     // opacity at the front edge, 0..1
uniform bool uFlat;       // drawing the flat picture under the see-through part
float opacity(float at) {
    return uFlat || at >= uClear ? 1.0 : mix(uFront, 1.0, smoothstep(0.0, uClear, at));
}
`;

    // Balls that lie on the surface: the formants of a voice. Each is a point
    // of WebGL (a square facing the viewer) with a lit sphere drawn in it.
    var BALL_VERTEX = SURFACE + `
uniform float uScale;    // canvas pixels for each CSS px
uniform float uRadius;   // of a ball at the front edge, CSS px
layout(location = 0) in vec2 aFlat;
layout(location = 1) in vec3 aColour;
out vec3 vColour;
out float vW;            // farness of the ball's middle
out float vPixels;       // radius on the screen, canvas pixels

// Height of the grid's triangles at p, which is not the same as level(p)
// between the grid's points.
float gridHeight(vec2 p) {
    vec2 size = vec2(uCell, uSize.y / float(uGrid.y - 1));
    vec2 q = (p + vec2(uPhase, 0.0)) / size;
    vec2 f = fract(q);
    vec2 o = floor(q) * size - vec2(uPhase, 0.0);
    float right = level(o + vec2(size.x, 0.0));
    float back = level(o + vec2(0.0, size.y));
    if (f.x + f.y < 1.0) {
        float corner = level(o);
        return corner + f.x * (right - corner) + f.y * (back - corner);
    }
    float corner = level(o + size);
    return corner + (1.0 - f.x) * (back - corner) + (1.0 - f.y) * (right - corner);
}

void main() {
    vec3 on = vec3(aFlat.x, aFlat.y * uDepth / uSize.y, gridHeight(aFlat) * uHeight);
    vec3 middle = on + normalize(normalAt(aFlat)) * uRadius;
    gl_Position = place(middle);
    vColour = aColour;
    vW = gl_Position.w;
    vPixels = uRadius * uScale / vW;
    // 1 px more on each side for the smooth edge.
    gl_PointSize = 2.0 * vPixels + 2.0;
}`;

    var BALL_FRAGMENT = `#version 300 es
precision highp float;
uniform float uDistance;
uniform float uRadius;
in vec3 vColour;
in float vW;
in float vPixels;
out vec4 colour;
void main() {
    vec2 p = (gl_PointCoord * 2.0 - 1.0) * (vPixels + 1.0) / vPixels;
    float r = length(p);
    float cover = clamp((1.0 - r) * vPixels + 0.5, 0.0, 1.0);
    if (cover <= 0.0) discard;
    float front = sqrt(max(0.0, 1.0 - r * r));
    // Light from the upper left, as on the surface. The edge is dark, so that
    // a ball stands out from a surface of its own colour.
    float lit = dot(vec3(p.x, -p.y, front), normalize(vec3(-0.45, 0.6, 0.75)));
    vec3 c = vColour * clamp(0.72 + 0.4 * lit, 0.45, 1.0);
    c += 0.5 * pow(max(lit, 0.0), 24.0);
    c *= mix(0.3, 1.0, smoothstep(0.0, 0.5, front));
    colour = vec4(c, cover);
    // The ball's own depth, so that the surface cuts it where they meet.
    float w = vW - front * uRadius / uDistance;
    gl_FragDepth = clamp((1.0645 - 0.5161 / w) * 0.5 + 0.5, 0.0, 1.0);
}`;
    // Radius of a ball at the front edge, CSS px. Balls are 6 px apart at the
    // closest (MIN_DOT_SPACING in src/canvas/voice_marks.rs).
    var BALL_RADIUS = 3.2;

    var FRAGMENT = `#version 300 es
precision highp float;
uniform sampler2D uLevel;
uniform sampler2D uMarks;
uniform sampler2D uColours;
uniform vec2 uSize;
uniform vec2 uBand;       // the part in colour, bottom to top, 0..1
uniform vec2 uData;       // start and end of the recording, px
uniform float uPlayhead;  // px, below -1e5 when hidden
uniform float uBehind;    // under the source layers: grey, at this brightness. Else -1
in vec2 vFlat;
in vec3 vNormal;
in float vCut;
out vec4 colour;
` + OPACITY + `
void main() {
    // Half a pixel inside the recording: a cut face at its start or end would
    // else be mixed with the empty picture beside it.
    float x = clamp(vFlat.x, uData.x + 0.5, max(uData.x, uData.y - 1.0) + 0.5);
    vec2 uv = vec2(x / uSize.x, 1.0 - vFlat.y / uSize.y);
    float v = texture(uLevel, uv).r;
    float at = vFlat.y / uSize.y;
    bool inBand = at >= uBand.x && at <= uBand.y;
    vec3 c = inBand ? texture(uColours, vec2((v * 255.0 + 0.5) / 256.0, 0.5)).rgb : vec3(v);
    // Light from the upper left, near the viewer. A flat part keeps its colour.
    vec3 sun = normalize(vec3(-0.45, -0.35, 0.82));
    float lit = dot(normalize(vNormal), sun) / sun.z;
    c *= clamp(0.55 + 0.45 * lit, 0.45, 1.3);
    c *= 1.0 - 0.75 * vCut;
    // Darker, so that the surface over it stands out.
    if (uFlat) c *= 0.8;
    // The same as grayscale(1) brightness(..) in style.css.
    if (uBehind >= 0.0) c = vec3(uBehind * dot(c, vec3(0.2126, 0.7152, 0.0722)));
    vec4 marks = texture(uMarks, uv);
    c = marks.rgb + c * (1.0 - marks.a);
    float d = abs(vFlat.x - uPlayhead) / max(fwidth(vFlat.x), 1e-4);
    c = mix(c, vec3(1.0, 0.314, 0.314), 0.9 * (1.0 - smoothstep(0.8, 1.8, d)));
    colour = vec4(c, opacity(at));
}`;

    // Writes the flat position under one pixel as two 16-bit numbers. Leaves out
    // what is more see-through than solid: the pointer is on what is seen there.
    var PICK = `#version 300 es
precision highp float;
uniform vec2 uSize;
in vec2 vFlat;
out vec4 colour;
` + OPACITY + `
vec2 split(float f) {
    float n = floor(clamp(f, 0.0, 1.0) * 65535.0 + 0.5);
    return vec2(floor(n / 256.0), mod(n, 256.0)) / 255.0;
}
void main() {
    if (opacity(vFlat.y / uSize.y) < 0.5) discard;
    colour = vec4(split(vFlat.x / uSize.x), split(vFlat.y / uSize.y));
}`;

    // A Shift+drag to the side, or a twist of two fingers, spins the surface like a
    // record, around the point where the drag began. Let go, it swings back as if on
    // a spring. Its size stays the same: what is far from that point can go off the
    // screen (the user asked for both).
    //
    // The spring: swings in radians per second, and how soon they die down. With
    // these it goes past its place once, by about a tenth, and rests after about a
    // second.
    var SPRING = 10;
    var DAMPING = 0.6;
    // The fastest that a flick can leave it spinning, radians per second.
    var MAX_SPIN_SPEED = 8;
    // How near to flat and to edge-on it can lean during a spin, radians.
    var MIN_LEAN = Math.PI / 18;
    var MAX_LEAN = Math.PI * 8 / 18;

    // Where a spring is 't' seconds after it was let go at 'from' with 'speed',
    // and the farthest that it can still get from its place.
    function spring(from, speed, t) {
        var fade = DAMPING * SPRING;
        var rate = SPRING * Math.sqrt(1 - DAMPING * DAMPING);
        var across = (speed + fade * from) / rate;
        var left = Math.exp(-fade * t);
        return {
            at: left * (from * Math.cos(rate * t) + across * Math.sin(rate * t)),
            most: left * (Math.abs(from) + Math.abs(across)),
        };
    }

    function compile(gl, vertex, fragment) {
        var program = gl.createProgram();
        [[gl.VERTEX_SHADER, vertex], [gl.FRAGMENT_SHADER, fragment]].forEach(function (s) {
            var shader = gl.createShader(s[0]);
            gl.shaderSource(shader, s[1]);
            gl.compileShader(shader);
            gl.attachShader(program, shader);
            gl.deleteShader(shader);
        });
        gl.linkProgram(program);
        if (!gl.getProgramParameter(program, gl.LINK_STATUS) && !gl.isContextLost()) {
            throw new Error('3D spectrogram shader: ' + (gl.getProgramInfoLog(program) || 'did not link'));
        }
        var at = {};
        var n = gl.getProgramParameter(program, gl.ACTIVE_UNIFORMS) || 0;
        for (var i = 0; i < n; i++) {
            var name = gl.getActiveUniform(program, i).name;
            at[name] = gl.getUniformLocation(program, name);
        }
        return { program: program, at: at };
    }

    // fixedScale: canvas pixels for each px of the flat picture. Left out, it
    // follows the screen (2 at most). A video export gives 1.
    function create(canvas, fixedScale) {
        var gl = canvas.getContext('webgl2', { alpha: false, antialias: true });
        if (!gl) return null;

        var surface, picker, balls, ballArray, ballData, levelTex, marksTex, coloursTex, indices, pickTarget;
        var indexCount = 0;
        var grid = '';
        // What was drawn last, so a moved playhead or a lost context can
        // draw again without the spectrogram.
        var last = null;
        var playhead = -1e6;
        var frame = 0;
        var disposed = false;
        // How far a drag has turned the surface around 'pivot', in radians: spun
        // (more than 0 moves the front edge to the right), and leaning back more
        // than the tilt. 'shift' is how far the pivot is from where it is seen
        // usually (across, up and away from the eye, px): not 0 after a surface
        // was grabbed while it swung back.
        var REST = { spin: 0, lean: 0, shift: [0, 0, 0] };
        var turn = REST;
        // A point of the surface: across from its left end, along from the front
        // edge, and height, px.
        var pivot = [0, 0, 0];
        // The turn when the drag began, and its latest places with their times.
        var held = null;
        var track = [];
        // After the drag: where it was let go, how fast it spun, and when.
        var loose = null;

        function texture(filter) {
            var t = gl.createTexture();
            gl.bindTexture(gl.TEXTURE_2D, t);
            gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, filter);
            gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, filter);
            gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
            gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
            return t;
        }

        function init() {
            surface = compile(gl, VERTEX, FRAGMENT);
            picker = compile(gl, VERTEX, PICK);
            balls = compile(gl, BALL_VERTEX, BALL_FRAGMENT);
            // Two numbers of place and three of colour for each ball. In an
            // array object of their own: the surface has no attributes.
            ballArray = gl.createVertexArray();
            ballData = gl.createBuffer();
            gl.bindVertexArray(ballArray);
            gl.bindBuffer(gl.ARRAY_BUFFER, ballData);
            gl.enableVertexAttribArray(0);
            gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 20, 0);
            gl.enableVertexAttribArray(1);
            gl.vertexAttribPointer(1, 3, gl.FLOAT, false, 20, 8);
            gl.bindVertexArray(null);
            levelTex = texture(gl.LINEAR);
            marksTex = texture(gl.LINEAR);
            coloursTex = texture(gl.LINEAR);
            indices = gl.createBuffer();
            grid = '';
            // One pixel, for pick().
            pickTarget = gl.createFramebuffer();
            gl.bindFramebuffer(gl.FRAMEBUFFER, pickTarget);
            var colour = gl.createRenderbuffer();
            gl.bindRenderbuffer(gl.RENDERBUFFER, colour);
            gl.renderbufferStorage(gl.RENDERBUFFER, gl.RGBA8, 1, 1);
            gl.framebufferRenderbuffer(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.RENDERBUFFER, colour);
            var depth = gl.createRenderbuffer();
            gl.bindRenderbuffer(gl.RENDERBUFFER, depth);
            gl.renderbufferStorage(gl.RENDERBUFFER, gl.DEPTH_COMPONENT24, 1, 1);
            gl.framebufferRenderbuffer(gl.FRAMEBUFFER, gl.DEPTH_ATTACHMENT, gl.RENDERBUFFER, depth);
            gl.bindFramebuffer(gl.FRAMEBUFFER, null);
            gl.enable(gl.DEPTH_TEST);
        }

        function isTurned() {
            return turn !== REST;
        }

        // Where a point is seen, from a point that the surface leans around by
        // 'tilt' after it was spun by 'spin'. The same sums are in place() in the
        // shader.
        function seenFrom(from, at, spin, tilt) {
            var x = at[0] - from[0], y = at[1] - from[1], z = at[2] - from[2];
            var along = Math.sin(spin) * x + Math.cos(spin) * y;
            return [
                Math.cos(spin) * x - Math.sin(spin) * y,
                along * Math.cos(tilt) + z * Math.sin(tilt),
                along * Math.sin(tilt) - z * Math.cos(tilt),
            ];
        }

        function usualTilt() {
            return Math.atan2(last.view.sin, last.view.cos);
        }

        // Where the pivot is seen now.
        function pivotSeen() {
            return seenFrom([0, 0, 0], pivot, 0, usualTilt()).map(function (v, i) { return v + turn.shift[i]; });
        }

        // Where a point is seen now.
        function seenNow(at) {
            var seen = pivotSeen();
            return seenFrom(pivot, at, turn.spin, usualTilt() + turn.lean).map(function (v, i) { return v + seen[i]; });
        }

        // The point of the surface at x, y on the screen (CSS px from the top left).
        // Where there is none: the nearest to it at the surface's usual place, or
        // null while it is turned.
        function pointAt(x, y) {
            var s = last.view;
            var right = x - s.width / 2;
            var up = s.height / 2 - y;
            var picked = pick(x, y);
            if (picked) {
                var on = [picked[0] * s.width + s.side, picked[1] * s.depth, 0];
                // Its height is the one at which it is seen at y.
                var tilt = usualTilt() + turn.lean;
                var low = seenNow(on);
                var high = (up * (1 + low[2] / s.distance) + s.height / 2 - low[1]) /
                    Math.max(1e-3, Math.sin(tilt) + up * Math.cos(tilt) / s.distance);
                on[2] = Math.max(0, Math.min(s.rise, high));
                return on;
            }
            if (isTurned()) return null;
            // As Floor::unproject in src/view_3d.rs.
            var along = (up + s.height / 2) * s.distance / Math.max(1e-6, s.cos * s.distance - up * s.sin);
            along = Math.max(0, Math.min(s.depth, along));
            var across = s.side + s.width / 2 + right * (1 + along * s.sin / s.distance);
            return [Math.max(s.start, Math.min(s.end, across)), along, 0];
        }

        // The triangles of the grid that are on the screen: fewer in each row
        // nearer the front. (Louder points are nearer the eye, so farther from
        // the middle. None beside the screen comes back onto it.) All of them
        // while the surface is turned, with a cut face under each edge.
        // A see-through surface is drawn from the back to the front, so that each
        // part is mixed with what is behind it.
        function setGrid(s) {
            var nx = s.nx, ny = s.ny;
            var all = isTurned();
            var clear = s.clear > 0;
            // Whether the next row, and the next column, is nearer the eye.
            var rowsNearer = Math.cos(turn.spin) < 0;
            var colsNearer = Math.sin(turn.spin) <= 0;
            var rowsUp = clear ? rowsNearer : !rowsNearer;
            var colsUp = !clear || colsNearer;
            var key = [nx, ny, s.width, s.side, s.cell, s.depth, s.sin, s.distance, clear, all, rowsUp, colsUp].join();
            if (key === grid) return;
            grid = key;
            var data = new Uint32Array((nx - 1) * (ny - 1) * 6 + (nx + ny) * 12);
            var k = 0;
            var low = nx * ny;
            // From two neighbours on an edge down to height 0.
            function wall(a, b) {
                data[k++] = a; data[k++] = b; data[k++] = a + low;
                data[k++] = b; data[k++] = b + low; data[k++] = a + low;
            }
            // The columns of row y that are drawn.
            function across(y) {
                if (all) return [0, nx - 1];
                var along = y / (ny - 1) * s.depth;
                var half = s.width / 2 * (1 + along * s.sin / s.distance);
                var middle = s.side + s.width / 2;
                // The columns can be moved left by up to one cell (uPhase).
                return [
                    Math.max(0, Math.floor((middle - half) / s.cell) - 1),
                    Math.min(nx - 1, Math.ceil((middle + half) / s.cell) + 1),
                ];
            }
            function edgeRow(y) {
                if (y > 0 && !all) return;
                var ends = across(y);
                for (var x = ends[0]; x < ends[1]; x++) wall(y * nx + x, y * nx + x + 1);
            }
            function edgeCol(x, y) {
                if (all) wall(y * nx + x, (y + 1) * nx + x);
            }
            edgeRow(rowsUp ? 0 : ny - 1);
            for (var i = 0; i < ny - 1; i++) {
                var y = rowsUp ? i : ny - 2 - i;
                var ends = across(y);
                var n = ends[1] - ends[0];
                edgeCol(colsUp ? 0 : nx - 1, y);
                for (var j = 0; j < n; j++) {
                    var a = y * nx + (colsUp ? ends[0] + j : ends[1] - 1 - j);
                    data[k++] = a; data[k++] = a + 1; data[k++] = a + nx;
                    data[k++] = a + 1; data[k++] = a + nx + 1; data[k++] = a + nx;
                }
                edgeCol(colsUp ? nx - 1 : 0, y);
            }
            edgeRow(rowsUp ? ny - 1 : 0);
            indexCount = k;
            gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, indices);
            gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, data.subarray(0, k), gl.STATIC_DRAW);
        }

        function upload(unit, tex, source, premultiply) {
            gl.activeTexture(gl.TEXTURE0 + unit);
            gl.bindTexture(gl.TEXTURE_2D, tex);
            gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, premultiply);
            gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, source);
        }

        function uploadAll() {
            upload(0, levelTex, last.level, false);
            upload(1, marksTex, last.marks, true);
            gl.activeTexture(gl.TEXTURE2);
            gl.bindTexture(gl.TEXTURE_2D, coloursTex);
            gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false);
            gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 256, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, last.colours);
            gl.bindBuffer(gl.ARRAY_BUFFER, ballData);
            gl.bufferData(gl.ARRAY_BUFFER, last.balls, gl.DYNAMIC_DRAW);
        }

        function setUniforms(p) {
            var s = last.view;
            gl.useProgram(p.program);
            var at = p.at;
            gl.uniform1i(at.uLevel, 0);
            gl.uniform1i(at.uMarks, 1);
            gl.uniform1i(at.uColours, 2);
            gl.uniform2f(at.uSize, s.width + 2 * s.side, s.height);
            gl.uniform2f(at.uView, s.side + s.width / 2, s.width);
            if (isTurned()) {
                var tilt = usualTilt() + turn.lean;
                gl.uniform2f(at.uTilt, Math.cos(tilt), Math.sin(tilt));
                gl.uniform2f(at.uSpin, Math.cos(turn.spin), Math.sin(turn.spin));
                gl.uniform3fv(at.uPivot, pivot);
                gl.uniform3fv(at.uPivotSeen, pivotSeen());
            } else {
                gl.uniform2f(at.uTilt, s.cos, s.sin);
            }
            gl.uniform1i(at.uSpun, isTurned() ? 1 : 0);
            gl.uniform1f(at.uDistance, s.distance);
            gl.uniform1f(at.uDepth, s.depth);
            gl.uniform1f(at.uHeight, s.rise);
            gl.uniform2i(at.uGrid, s.nx, s.ny);
            gl.uniform1f(at.uCell, s.cell);
            gl.uniform1f(at.uPhase, s.phase);
            gl.uniform1f(at.uTap, Math.max(1, Math.round(s.cell * 0.4)));
            gl.uniform2f(at.uBand, s.bandLo, s.bandHi);
            gl.uniform2f(at.uData, s.start, s.end);
            gl.uniform1f(at.uPlayhead, playhead + s.side);
            gl.uniform1f(at.uBehind, s.behind);
            gl.uniform1f(at.uClear, s.clear);
            gl.uniform1f(at.uFront, s.front);
            gl.uniform1i(at.uFlat, 0);
        }

        function drawBalls() {
            var n = last.balls.length / 5;
            if (!n) return;
            setUniforms(balls);
            gl.uniform1f(balls.at.uScale, canvas.width / last.view.width);
            gl.uniform1f(balls.at.uRadius, BALL_RADIUS);
            gl.enable(gl.BLEND);
            gl.blendFunc(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA);
            gl.bindVertexArray(ballArray);
            gl.drawArrays(gl.POINTS, 0, n);
            gl.bindVertexArray(null);
            gl.disable(gl.BLEND);
        }

        function run(p) {
            setUniforms(p);
            gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, indices);
            gl.drawElements(gl.TRIANGLES, indexCount, gl.UNSIGNED_INT, 0);
        }

        // The flat picture where the surface's floor is. It is seen through the
        // surface, so the low frequencies are still there, at their own height
        // on the frequency strip.
        function runFlat(p) {
            setUniforms(p);
            gl.uniform1f(p.at.uHeight, 0);
            gl.uniform1i(p.at.uFlat, 1);
            // A flat picture needs only its corners.
            gl.uniform2i(p.at.uGrid, 2, 2);
            gl.uniform1f(p.at.uCell, last.view.width + 2 * last.view.side);
            gl.uniform1f(p.at.uPhase, 0);
            gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
            // The surface is over it everywhere, also where its height is 0.
            gl.clear(gl.DEPTH_BUFFER_BIT);
        }

        function runSeeThrough() {
            runFlat(surface);
            gl.enable(gl.BLEND);
            gl.blendFunc(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA);
            run(surface);
            gl.disable(gl.BLEND);
            if (!last.balls.length) return;
            // Only the solid part hides balls behind it.
            gl.clear(gl.DEPTH_BUFFER_BIT);
            gl.colorMask(false, false, false, false);
            run(picker);
            gl.colorMask(true, true, true, true);
        }

        // Moves a surface that was let go to where its spring has it now.
        function swingBack() {
            if (!loose) return;
            var t = (performance.now() - loose.since) / 1000;
            var spin = spring(loose.spin, loose.speed, t);
            var lean = spring(loose.lean, 0, t);
            var shift = loose.shift.map(function (v) { return spring(v, 0, t); });
            var px = Math.max(shift[0].most, shift[1].most, shift[2].most);
            // 0.001 radians is at most 2 px at the surface's corners.
            if (Math.max(spin.most, lean.most) < 0.001 && px < 0.5) rest();
            else turn = { spin: spin.at, lean: lean.at, shift: shift.map(function (v) { return v.at; }) };
        }

        function rest() {
            loose = null;
            turn = REST;
            // style.css hides what is drawn at the surface's usual place meanwhile.
            canvas.removeAttribute('data-spinning');
        }

        function repaintSoon() {
            if (!frame && !disposed) frame = requestAnimationFrame(paint);
        }

        function paint() {
            if (frame) cancelAnimationFrame(frame);
            frame = 0;
            if (disposed || !last || gl.isContextLost()) return;
            swingBack();
            setGrid(last.view);
            if (loose) repaintSoon();
            var scale = fixedScale || Math.min(window.devicePixelRatio || 1, 2);
            var w = Math.round(last.view.width * scale);
            var h = Math.round(last.view.height * scale);
            if (canvas.width !== w || canvas.height !== h) {
                canvas.width = w;
                canvas.height = h;
            }
            gl.bindFramebuffer(gl.FRAMEBUFFER, null);
            gl.viewport(0, 0, w, h);
            // Lighter than black, so the surface's edges can be seen.
            gl.clearColor(0.09, 0.09, 0.09, 1);
            gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
            if (last.view.clear > 0) runSeeThrough();
            else run(surface);
            drawBalls();
        }

        // The flat position [x, y up from the bottom], each 0 to 1 over the
        // view, of the point of the surface seen at x, y (CSS px from the top
        // left). x is below 0 or above 1 beside the view, nearer the back.
        // null where there is no surface.
        function pick(x, y) {
            if (disposed || !last || gl.isContextLost()) return null;
            var w = last.view.width, h = last.view.height;
            if (x < 0 || y < 0 || x >= w || y >= h) return null;
            gl.bindFramebuffer(gl.FRAMEBUFFER, pickTarget);
            gl.viewport(-Math.floor(x), -Math.floor(h - 1 - y), w, h);
            gl.clearColor(0, 0, 0, 0);
            gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
            if (last.view.clear > 0) runFlat(picker);
            run(picker);
            var px = new Uint8Array(4);
            gl.readPixels(0, 0, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, px);
            gl.bindFramebuffer(gl.FRAMEBUFFER, null);
            // Still the clear colour: no surface here. (The surface's
            // front left corner reads the same. The caller then works out
            // the position from the floor, which is right there.)
            if (!px[0] && !px[1] && !px[2] && !px[3]) return null;
            var side = last.view.side;
            var across = (px[0] * 256 + px[1]) / 65535 * (w + 2 * side) - side;
            return [across / w, (px[2] * 256 + px[3]) / 65535];
        }

        function onLost(ev) { ev.preventDefault(); }
        function onRestored() {
            if (disposed) return;
            init();
            if (!last) return;
            uploadAll();
            paint();
        }
        canvas.addEventListener('webglcontextlost', onLost);
        canvas.addEventListener('webglcontextrestored', onRestored);
        init();

        return {
            // level: the spectrogram in grey, marks: the overlays, both
            // canvases of the flat picture's size: width + 2 * side by height.
            // colours: 256 RGBA colours.
            // balls: x, y up from the bottom (px on the flat picture), red,
            // green and blue (0 to 1) of each, the farthest first.
            draw: function (level, marks, colours, balls, v) {
                last = {
                    level: level,
                    marks: marks,
                    colours: colours,
                    balls: balls,
                    view: {
                        width: v[0], height: v[1], cos: v[2], sin: v[3], distance: v[4],
                        depth: v[5], rise: v[6], nx: v[7], ny: v[8], cell: v[9],
                        phase: v[10], bandLo: v[11], bandHi: v[12], start: v[13], end: v[14],
                        behind: v[15], side: v[16], clear: v[17], front: v[18],
                    },
                };
                if (disposed || gl.isContextLost()) return;
                uploadAll();
                paint();
            },
            // x: px from the left edge of the view.
            playhead: function (x) {
                if (x === playhead) return;
                playhead = x;
                repaintSoon();
            },
            // Moves the playhead and draws now, not at the next animation
            // frame: a video export copies the canvas straight after.
            repaint: function (x) {
                playhead = x;
                paint();
            },
            // A drag that turns the surface begins at x, y on the screen (CSS px from
            // the top left; left out: the middle): it turns around the point seen
            // there. It stays as it is now, also in the middle of swinging back.
            hold: function (x, y) {
                if (!last) return;
                if (x === undefined) x = last.view.width / 2;
                if (y === undefined) y = last.view.height / 2;
                swingBack();
                loose = null;
                var on = pointAt(x, y);
                if (on) {
                    var seen = seenNow(on);
                    var usual = seenFrom([0, 0, 0], on, 0, usualTilt());
                    pivot = on;
                    if (isTurned()) {
                        turn = {
                            spin: turn.spin,
                            lean: turn.lean,
                            shift: seen.map(function (v, i) { return v - usual[i]; }),
                        };
                    }
                }
                held = turn;
                track = [];
            },
            // Turned by this much since hold(), in radians: see 'turn'.
            turn: function (spin, lean) {
                if (!held || !last) return;
                var tilt = usualTilt();
                turn = {
                    spin: held.spin + spin,
                    lean: Math.max(MIN_LEAN, Math.min(MAX_LEAN, tilt + held.lean + lean)) - tilt,
                    shift: held.shift,
                };
                var now = performance.now();
                track.push([now, turn.spin]);
                while (now - track[0][0] > 100) track.shift();
                if (!canvas.hasAttribute('data-spinning')) canvas.setAttribute('data-spinning', '');
                repaintSoon();
            },
            // How far it is spun now, in radians. 0 at rest.
            angle: function () {
                return turn.spin;
            },
            // The drag ends: the surface swings back the shorter way round.
            letGo: function () {
                if (!held) return;
                held = null;
                var now = performance.now();
                var speed = 0;
                if (track.length > 1 && now - track[track.length - 1][0] < 50) {
                    speed = (turn.spin - track[0][1]) / Math.max(0.016, (now - track[0][0]) / 1000);
                }
                // Half a turn goes back the way it came.
                var round = turn.spin / (2 * Math.PI);
                round = Math.sign(round) * Math.ceil(Math.abs(round) - 0.5 - 1e-6);
                loose = {
                    spin: turn.spin - 2 * Math.PI * round,
                    lean: turn.lean,
                    shift: turn.shift,
                    speed: Math.max(-MAX_SPIN_SPEED, Math.min(MAX_SPIN_SPEED, speed)),
                    since: now,
                };
                if (window.matchMedia('(prefers-reduced-motion: reduce)').matches) rest();
                repaintSoon();
            },
            pick: pick,
            dispose: function () {
                disposed = true;
                last = null;
                if (frame) cancelAnimationFrame(frame);
                canvas.removeEventListener('webglcontextlost', onLost);
                canvas.removeEventListener('webglcontextrestored', onRestored);
                // Browsers keep only a few WebGL contexts at once.
                var lose = gl.getExtension('WEBGL_lose_context');
                if (lose) lose.loseContext();
            },
        };
    }

    window.oversampleSpectrogram3d = { create: create };
})();
