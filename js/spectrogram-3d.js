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

// How many times farther from the eye than the front edge.
float farness(float along, float h) {
    return (uDistance + along * uTilt.y - h * uTilt.x) / uDistance;
}

// Where a point is on the screen: px from the left, px along the surface from
// the front edge, and px above the floor.
vec4 place(vec3 at) {
    float up = at.y * uTilt.x + at.z * uTilt.y;
    float w = farness(at.y, at.z);
    return vec4(
        (at.x - uView.x) * 2.0 / uView.y,
        (up - uSize.y * 0.5) * 2.0 / uSize.y,
        // Nearest -1, farthest 1, for w from 0.25 to 8.
        1.0645 * w - 0.5161,
        w);
}
`;

    var VERTEX = SURFACE + `
out vec2 vFlat;
out vec3 vNormal;
out float vCut;          // 1 at the bottom of the cut face, 0 on the surface

void main() {
    int col = gl_VertexID % uGrid.x;
    int row = gl_VertexID / uGrid.x;
    // Columns stay on the same moments of the recording while it scrolls, so
    // the surface moves as one piece. Row 0 repeats the front edge at height
    // 0: the cut face under the front edge.
    vec2 p = vec2(
        float(col) * uCell - uPhase,
        float(max(row - 1, 0)) / float(uGrid.y - 2) * uSize.y);
    p.x = clamp(p.x, 0.0, uSize.x);
    float h = row == 0 ? 0.0 : level(p) * uHeight;
    vNormal = normalAt(p);
    vFlat = p;
    vCut = row == 0 ? 1.0 : 0.0;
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
    vec2 size = vec2(uCell, uSize.y / float(uGrid.y - 2));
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
    if (vFlat.x < uData.x || vFlat.x > uData.y) discard;
    vec2 uv = vec2(vFlat.x / uSize.x, 1.0 - vFlat.y / uSize.y);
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
uniform vec2 uData;
in vec2 vFlat;
out vec4 colour;
` + OPACITY + `
vec2 split(float f) {
    float n = floor(clamp(f, 0.0, 1.0) * 65535.0 + 0.5);
    return vec2(floor(n / 256.0), mod(n, 256.0)) / 255.0;
}
void main() {
    if (vFlat.x < uData.x || vFlat.x > uData.y) discard;
    if (opacity(vFlat.y / uSize.y) < 0.5) discard;
    colour = vec4(split(vFlat.x / uSize.x), split(vFlat.y / uSize.y));
}`;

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

        // The triangles of the grid that are on the screen: fewer in each row
        // nearer the front. (Louder points are nearer the eye, so farther from
        // the middle. None beside the screen comes back onto it.)
        // A see-through surface is drawn from the back to the front, so that each
        // part is mixed with what is behind it.
        function setGrid(s) {
            var nx = s.nx, ny = s.ny;
            var key = [nx, ny, s.width, s.side, s.cell, s.depth, s.sin, s.distance, s.clear > 0].join();
            if (key === grid) return;
            grid = key;
            var data = new Uint32Array((nx - 1) * (ny - 1) * 6);
            var k = 0;
            for (var i = 0; i < ny - 1; i++) {
                var y = s.clear > 0 ? ny - 2 - i : i;
                // Row y + 1 is the farther one.
                var along = Math.min(y / (ny - 2), 1) * s.depth;
                var half = s.width / 2 * (1 + along * s.sin / s.distance);
                var middle = s.side + s.width / 2;
                // The columns can be moved left by up to one cell (uPhase).
                var from = Math.max(0, Math.floor((middle - half) / s.cell) - 1);
                var to = Math.min(nx - 1, Math.ceil((middle + half) / s.cell) + 1);
                for (var x = from; x < to; x++) {
                    var a = y * nx + x;
                    data[k++] = a; data[k++] = a + 1; data[k++] = a + nx;
                    data[k++] = a + 1; data[k++] = a + nx + 1; data[k++] = a + nx;
                }
            }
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
            gl.uniform2f(at.uTilt, s.cos, s.sin);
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
            // A flat picture needs only its corners: rows 1 and 2 of a grid of
            // 2 by 3 points.
            gl.uniform2i(p.at.uGrid, 2, 3);
            gl.uniform1f(p.at.uCell, last.view.width + 2 * last.view.side);
            gl.uniform1f(p.at.uPhase, 0);
            gl.drawArrays(gl.TRIANGLE_STRIP, 2, 4);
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

        function paint() {
            if (frame) cancelAnimationFrame(frame);
            frame = 0;
            if (disposed || !last || gl.isContextLost()) return;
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

        function onLost(ev) { ev.preventDefault(); }
        function onRestored() {
            if (disposed) return;
            init();
            if (!last) return;
            setGrid(last.view);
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
                setGrid(last.view);
                uploadAll();
                paint();
            },
            // x: px from the left edge of the view.
            playhead: function (x) {
                if (x === playhead) return;
                playhead = x;
                if (!frame) frame = requestAnimationFrame(paint);
            },
            // Moves the playhead and draws now, not at the next animation
            // frame: a video export copies the canvas straight after.
            repaint: function (x) {
                playhead = x;
                paint();
            },
            // The flat position [x, y up from the bottom], each 0 to 1 over the
            // view, of the point of the surface seen at x, y (CSS px from the top
            // left). x is below 0 or above 1 beside the view, nearer the back.
            // null where there is no surface.
            pick: function (x, y) {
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
            },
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
