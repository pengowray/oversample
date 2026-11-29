// World map for choosing a location (src/components/map_pick.rs).
//
// Drawn by Leaflet 1.9.4 (BSD-2-Clause, js/leaflet-1.9.4.*), which is loaded
// the first time the map opens. The only layer is the app's own country
// outlines: no tile server, so no map view leaves the device.
//
// Called from Rust:
//   oversampleMapPick.show(el, outlines, opts, onClick, onHover) -> Promise
//     outlines: [[name, [ring, ...]], ...], each ring flat [lon, lat, ...]
//       (Float32Array or Array). Keep passing the same object: the converted
//       outlines are cached against it.
//     opts: { lat, lon, km } (lat and lon null for none, km null for no circle)
//     onClick(lat, lon): a click or tap on the map, longitude in -180..180.
//     onHover(lat, lon) -> name or "": the country under the mouse pointer.
//   oversampleMapPick.setPoint(el, lat, lon, km)  marker and circle
//   oversampleMapPick.destroy(el)
(function () {
    var JS_SRC = 'leaflet-1.9.4.js';
    var CSS_HREF = 'leaflet-1.9.4.css';
    var loading = null;

    function loadLeaflet() {
        if (window.L && window.L.map) return Promise.resolve(window.L);
        if (loading) return loading;
        loading = new Promise(function (resolve, reject) {
            if (!document.querySelector('link[href="' + CSS_HREF + '"]')) {
                var link = document.createElement('link');
                link.rel = 'stylesheet';
                link.href = CSS_HREF;
                document.head.appendChild(link);
            }
            var s = document.createElement('script');
            s.src = JS_SRC;
            s.async = true;
            s.onload = function () { resolve(window.L); };
            s.onerror = function () {
                loading = null;
                reject(new Error(JS_SRC + ' is missing or blocked'));
            };
            document.head.appendChild(s);
        });
        return loading;
    }

    // Colours. Land is lighter than the sea so coasts read without tiles;
    // the chosen point is amber, as the selected item is elsewhere in the app.
    var SEA = '#141a22';
    var LAND = '#2a3038';
    var BORDER = '#5f6874';
    var PICK = '#f5b041';

    // Shoelace area of a flat [lon, lat, ...] ring, with longitude scaled by
    // cos(latitude) so far-north rings do not win on degrees alone.
    function ringArea(r) {
        var n = r.length / 2, a = 0, k = Math.cos(r[1] * Math.PI / 180);
        for (var i = 0, j = n - 1; i < n; j = i++) {
            a += (r[2 * j] - r[2 * i]) * (r[2 * j + 1] + r[2 * i + 1]);
        }
        return Math.abs(a / 2) * k;
    }

    // A point inside the ring for the country's name: the ring's centroid
    // latitude, and the middle of the widest stretch of land along it.
    function labelPoint(r) {
        var n = r.length / 2, sx = 0, sy = 0, minX = Infinity, maxX = -Infinity;
        for (var i = 0; i < n; i++) {
            var x = r[2 * i];
            sx += x; sy += r[2 * i + 1];
            if (x < minX) minX = x;
            if (x > maxX) maxX = x;
        }
        var lat = sy / n, xs = [];
        for (var a = 0, b = n - 1; a < n; b = a++) {
            var ya = r[2 * a + 1], yb = r[2 * b + 1];
            if ((ya > lat) !== (yb > lat)) {
                var xa = r[2 * a], xb = r[2 * b];
                xs.push(xa + (lat - ya) * (xb - xa) / (yb - ya));
            }
        }
        xs.sort(function (p, q) { return p - q; });
        var best = null;
        for (var m = 0; m + 1 < xs.length; m += 2) {
            if (!best || xs[m + 1] - xs[m] > best[1] - best[0]) best = [xs[m], xs[m + 1]];
        }
        // w is the width of that stretch: the name is shown only where it fits.
        if (!best) return { lat: lat, lon: sx / n, w: maxX - minX };
        return { lat: lat, lon: (best[0] + best[1]) / 2, w: best[1] - best[0] };
    }

    // Leaflet lat-lng arrays and label points, converted once per outlines object.
    var prepared = new WeakMap();
    function prepare(outlines) {
        var p = prepared.get(outlines);
        if (p) return p;
        p = [];
        for (var c = 0; c < outlines.length; c++) {
            var name = outlines[c][0], rings = outlines[c][1];
            var latlngs = [], biggest = null, biggestArea = -1;
            for (var r = 0; r < rings.length; r++) {
                var ring = rings[r], pts = new Array(ring.length / 2);
                for (var i = 0; i < pts.length; i++) pts[i] = [ring[2 * i + 1], ring[2 * i]];
                latlngs.push(pts);
                var area = ringArea(ring);
                if (area > biggestArea) { biggestArea = area; biggest = ring; }
            }
            p.push({ name: name, latlngs: latlngs, label: biggest ? labelPoint(biggest) : null, area: biggestArea });
        }
        // Largest first, so a large country's name wins a clash with a neighbour's.
        p.labelOrder = p.map(function (_, i) { return i; })
            .filter(function (i) { return p[i].label; })
            .sort(function (a, b) { return p[b].area - p[a].area; });
        prepared.set(outlines, p);
        return p;
    }

    // Names that fit inside their country at the current zoom and do not
    // overlap a name already placed or the chosen point.
    var LABEL_FONT_PX = 11;
    var CHAR_PX = 6.2;
    function placeLabels(st) {
        var map = st.map, L = window.L, size = map.getSize();
        var placed = [];
        if (st.marker) {
            var m = map.latLngToContainerPoint(st.marker.getLatLng());
            placed.push([m.x - 8, m.y - 8, m.x + 8, m.y + 8]);
        }
        var keep = {};
        for (var k = 0; k < st.data.labelOrder.length; k++) {
            var idx = st.data.labelOrder[k], d = st.data[idx], lab = d.label;
            var pt = map.latLngToContainerPoint([lab.lat, lab.lon]);
            var tw = d.name.length * CHAR_PX + 4, th = LABEL_FONT_PX + 4;
            // Only names that fit wholly inside the map, so none is cut at an edge.
            if (pt.x - tw / 2 < 2 || pt.x + tw / 2 > size.x - 2 || pt.y - th / 2 < 2 || pt.y + th / 2 > size.y - 2) continue;
            // The width of the land on screen along the name's line.
            var west = map.latLngToContainerPoint([lab.lat, lab.lon - lab.w / 2]);
            var east = map.latLngToContainerPoint([lab.lat, lab.lon + lab.w / 2]);
            if (Math.abs(east.x - west.x) < tw * 0.8) continue;
            var box = [pt.x - tw / 2 - 3, pt.y - th / 2 - 2, pt.x + tw / 2 + 3, pt.y + th / 2 + 2];
            var clash = false;
            for (var q = 0; q < placed.length && !clash; q++) {
                var o = placed[q];
                clash = box[0] < o[2] && box[2] > o[0] && box[1] < o[3] && box[3] > o[1];
            }
            if (clash) continue;
            placed.push(box);
            keep[idx] = true;
            if (!st.labels[idx]) {
                st.labels[idx] = L.marker([lab.lat, lab.lon], {
                    icon: L.divIcon({ className: 'map-pick-label', html: '', iconSize: null }),
                    interactive: false,
                    keyboard: false,
                });
                st.labels[idx].on('add', (function (marker, text) {
                    return function () {
                        var e = marker.getElement();
                        if (e) e.textContent = text;
                    };
                })(st.labels[idx], d.name));
            }
            if (!st.labelLayer.hasLayer(st.labels[idx])) st.labelLayer.addLayer(st.labels[idx]);
        }
        for (var key in st.labels) {
            if (!keep[key] && st.labelLayer.hasLayer(st.labels[key])) st.labelLayer.removeLayer(st.labels[key]);
        }
    }

    function wrapLon(lon) {
        return ((lon + 180) % 360 + 360) % 360 - 180;
    }

    function setPoint(el, lat, lon, km) {
        var st = el && el._mapPick;
        if (!st) return;
        var L = window.L, map = st.map;
        if (lat == null || lon == null) {
            if (st.marker) { map.removeLayer(st.marker); st.marker = null; }
            if (st.circle) { map.removeLayer(st.circle); st.circle = null; }
            return;
        }
        var ll = L.latLng(lat, lon);
        if (km) {
            if (!st.circle) {
                st.circle = L.circle(ll, {
                    radius: km * 1000, color: PICK, weight: 1.5, fillColor: PICK,
                    fillOpacity: 0.12, interactive: false,
                }).addTo(map);
            } else {
                st.circle.setLatLng(ll).setRadius(km * 1000);
            }
        } else if (st.circle) {
            map.removeLayer(st.circle);
            st.circle = null;
        }
        if (!st.marker) {
            st.marker = L.circleMarker(ll, {
                radius: 6, color: '#ffffff', weight: 2, fillColor: PICK, fillOpacity: 1,
                interactive: false,
            }).addTo(map);
        } else {
            st.marker.setLatLng(ll);
        }
        placeLabels(st);
    }

    function show(el, outlines, opts, onClick, onHover) {
        return loadLeaflet().then(function (L) {
            if (!el.isConnected) return;
            destroy(el);
            var data = prepare(outlines);
            var renderer = L.canvas({ padding: 0.3 });
            var map = L.map(el, {
                renderer: renderer,
                // The default attribution is a link to leafletjs.com; the
                // licence is kept beside the vendored file instead.
                attributionControl: false,
                maxBounds: [[-85, -180], [85, 180]],
                maxBoundsViscosity: 1,
                zoomSnap: 0.25,
                zoomDelta: 0.5,
                wheelPxPerZoomLevel: 90,
                maxZoom: 10,
                worldCopyJump: false,
            });
            el.style.background = SEA;
            var st = { map: map, data: data, labels: {}, marker: null, circle: null };
            el._mapPick = st;

            // At the smallest zoom the world is as wide as the map.
            function fitMinZoom() {
                var w = Math.max(1, el.clientWidth);
                var z = Math.log2(w / 256);
                map.setMinZoom(Math.floor(z * 4) / 4);
            }
            fitMinZoom();

            var style = {
                renderer: renderer, color: BORDER, weight: 0.7, fillColor: LAND,
                fillOpacity: 1, interactive: false, smoothFactor: 1,
            };
            for (var i = 0; i < data.length; i++) L.polygon(data[i].latlngs, style).addTo(map);
            st.labelLayer = L.layerGroup().addTo(map);

            var hasPoint = opts && opts.lat != null && opts.lon != null;
            if (hasPoint && opts.km) {
                var b = L.latLng(opts.lat, opts.lon).toBounds(opts.km * 1000 * 2);
                map.fitBounds(b.pad(2.5), { maxZoom: 6, animate: false });
            } else if (hasPoint) {
                map.setView([opts.lat, opts.lon], 5, { animate: false });
            } else if (el.clientHeight > el.clientWidth * 1.1) {
                // A phone held upright: fill the height with the land between
                // 50 S and 72 N and let the sides run off, rather than a thin
                // strip of world with Antarctica the largest thing on it.
                var z = map.getBoundsZoom([[-50, -20], [72, 20]]);
                map.setView([20, 10], Math.min(z, map.getMinZoom() + 1.5), { animate: false });
            } else {
                map.fitBounds([[-50, -170], [72, 180]], { animate: false });
            }
            if (hasPoint) setPoint(el, opts.lat, opts.lon, opts.km);

            map.on('click', function (e) {
                onClick(e.latlng.lat, wrapLon(e.latlng.lng));
            });
            map.on('zoomend moveend', function () { placeLabels(st); });
            placeLabels(st);

            // Enter chooses the middle of the map, so the map can be used
            // from the keyboard (arrow keys pan, + and - zoom).
            st.onKey = function (ev) {
                if (ev.key === 'Enter' && ev.target === el) {
                    var c = map.getCenter();
                    onClick(c.lat, wrapLon(c.lng));
                    ev.preventDefault();
                }
            };
            el.addEventListener('keydown', st.onKey);

            // The country name beside the mouse pointer. Pointer events, not
            // Leaflet's mousemove, so a tap on a touch screen (which also
            // sends mouse events) does not leave a name on screen.
            var hover = document.createElement('div');
            hover.className = 'map-pick-hover';
            hover.hidden = true;
            el.appendChild(hover);
            var pending = null, frame = 0;
            st.onPointerMove = function (ev) {
                if (ev.pointerType !== 'mouse') { hover.hidden = true; return; }
                pending = ev;
                if (frame) return;
                frame = requestAnimationFrame(function () {
                    frame = 0;
                    if (!el._mapPick) return;
                    var cp = map.mouseEventToContainerPoint(pending);
                    var ll = map.containerPointToLatLng(cp);
                    var name = onHover ? onHover(ll.lat, wrapLon(ll.lng)) : '';
                    if (!name) { hover.hidden = true; return; }
                    hover.textContent = name;
                    hover.hidden = false;
                    var x = cp.x + 14, y = cp.y + 14;
                    var w = hover.offsetWidth, h = hover.offsetHeight;
                    if (x + w > el.clientWidth - 4) x = cp.x - w - 10;
                    if (y + h > el.clientHeight - 4) y = cp.y - h - 10;
                    hover.style.transform = 'translate(' + x + 'px,' + y + 'px)';
                });
            };
            st.onPointerLeave = function () { hover.hidden = true; };
            map.on('zoomstart movestart', st.onPointerLeave);

            // Leaflet focuses the map on every press. Show the focus ring
            // (.map-pick-kbd-focus on the map's parent) only when the focus
            // came from the keyboard.
            var pressed = false;
            st.onPress = function () { pressed = true; };
            st.onFocus = function () {
                if (!pressed && el.parentNode) el.parentNode.classList.add('map-pick-kbd-focus');
                pressed = false;
            };
            st.onBlur = function () {
                if (el.parentNode) el.parentNode.classList.remove('map-pick-kbd-focus');
            };
            el.addEventListener('pointerdown', st.onPress, true);
            el.addEventListener('focus', st.onFocus);
            el.addEventListener('blur', st.onBlur);
            el.addEventListener('pointermove', st.onPointerMove);
            el.addEventListener('pointerdown', st.onPointerMove);
            el.addEventListener('pointerleave', st.onPointerLeave);

            st.resize = new ResizeObserver(function () {
                map.invalidateSize({ animate: false });
                fitMinZoom();
            });
            st.resize.observe(el);
        });
    }

    function destroy(el) {
        var st = el && el._mapPick;
        if (!st) return;
        if (st.resize) st.resize.disconnect();
        if (st.onKey) el.removeEventListener('keydown', st.onKey);
        el.removeEventListener('pointermove', st.onPointerMove);
        el.removeEventListener('pointerdown', st.onPointerMove);
        el.removeEventListener('pointerleave', st.onPointerLeave);
        el.removeEventListener('pointerdown', st.onPress, true);
        el.removeEventListener('focus', st.onFocus);
        el.removeEventListener('blur', st.onBlur);
        st.onBlur();
        st.map.remove();
        var hover = el.querySelector('.map-pick-hover');
        if (hover) hover.remove();
        el._mapPick = null;
    }

    window.oversampleMapPick = { show: show, setPoint: setPoint, destroy: destroy };
})();
