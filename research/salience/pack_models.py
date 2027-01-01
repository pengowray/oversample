"""Makes js/garden/parts.glb, the models of the Garden in the app, from viewer/echo.glb and
viewer/players.glb: the same models with fewer bits (KHR_mesh_quantization).

  python pack_models.py

Positions get 16 bits over a model's largest coordinate, normals and colours 8. The largest
coordinate is the scale of the model's node; js/garden/garden.js puts it into the positions.

Run lighten_models.mjs after it: that adds the lighter copies for phones to the file.
"""

import gzip
import json
import os
import struct

import numpy as np

HERE = os.path.dirname(os.path.abspath(__file__))
TYPES = {5120: "i1", 5121: "u1", 5122: "<i2", 5123: "<u2", 5125: "<u4", 5126: "<f4"}
WIDE = {"SCALAR": 1, "VEC3": 3, "VEC4": 4}


def main():
    views, accessors, blob, done, before = [], [], bytearray(), {}, 0
    out = None

    def add(x, kind, shape, target, **more):
        # Each vertex starts at a multiple of 4 bytes.
        stride = -(-x.shape[1] * x.itemsize // 4) * 4 if target == 34962 else x.itemsize
        raw = np.zeros((len(x), stride), np.uint8)
        raw[:, : x.shape[1] * x.itemsize] = x.view(np.uint8).reshape(len(x), -1)
        while len(blob) % 4:
            blob.append(0)
        view = dict(buffer=0, byteOffset=len(blob), byteLength=raw.size, target=target)
        views.append({**view, "byteStride": stride} if target == 34962 else view)
        blob.extend(raw.tobytes())
        accessors.append(dict(bufferView=len(views) - 1, componentType=kind, count=len(x), type=shape, **more))
        return len(accessors) - 1

    for file in ("echo", "players"):
        b = open(f"{HERE}/viewer/{file}.glb", "rb").read()
        before += len(b)
        n = struct.unpack("<I", b[12:16])[0]
        g, data = json.loads(b[20 : 20 + n]), b[28 + n :]

        def read(i):
            a = g["accessors"][i]
            v = g["bufferViews"][a["bufferView"]]
            at = v.get("byteOffset", 0) + a.get("byteOffset", 0)
            return np.frombuffer(data, TYPES[a["componentType"]], a["count"] * WIDE[a["type"]], at).reshape(a["count"], -1)

        for node in g["nodes"]:
            m = node["mesh"]
            assert (file, m) not in done and not {"scale", "rotation", "translation"} & set(node)
            prims = g["meshes"][m]["primitives"]
            size = max(float(np.abs(read(p["attributes"]["POSITION"])).max()) for p in prims)
            node["scale"] = [size] * 3
            for p in prims:
                A = p["attributes"]
                q = np.round(read(A["POSITION"]) / size * 32767).astype("<i2")
                low, high = ([int(v) for v in f(0)] for f in (q.min, q.max))
                dye = read(A["COLOR_0"]) / 65535
                p["attributes"] = dict(
                    POSITION=add(q, 5122, "VEC3", 34962, normalized=True, min=low, max=high),
                    NORMAL=add(np.round(read(A["NORMAL"]) * 127).astype("i1"), 5120, "VEC3", 34962, normalized=True),
                    COLOR_0=add(np.round(dye * 255).astype("u1"), 5121, "VEC4", 34962, normalized=True),
                )
                i = read(p["indices"])
                p["indices"] = add(i, g["accessors"][p["indices"]]["componentType"], "SCALAR", 34963)
            done[file, m] = size
        if out is None:
            out = g
            continue
        # The second file's materials are those of the first with the same names.
        names = [m["name"] for m in out["materials"]]
        for node in g["nodes"]:
            mesh = g["meshes"][node["mesh"]]
            for p in mesh["primitives"]:
                p["material"] = names.index(g["materials"][p["material"]]["name"])
            node["mesh"] = len(out["meshes"])
            out["meshes"].append(mesh)
            out["scenes"][0]["nodes"].append(len(out["nodes"]))
            out["nodes"].append(node)
    g = out
    g.update(bufferViews=views, accessors=accessors, buffers=[dict(byteLength=len(blob))])
    g["extensionsUsed"] = g["extensionsRequired"] = ["KHR_mesh_quantization"]
    head = json.dumps(g, separators=(",", ":")).encode()
    head += b" " * (-len(head) % 4)
    blob += b"\0" * (-len(blob) % 4)
    out = struct.pack("<4sII", b"glTF", 2, 28 + len(head) + len(blob)) + struct.pack("<I4s", len(head), b"JSON") + head + struct.pack("<I4s", len(blob), b"BIN\0") + blob
    path = f"{HERE}/../../js/garden/parts.glb"
    if os.path.islink(path):
        os.remove(path)
    open(path, "wb").write(out)
    print(f"{len(done)} models, {before / 1e6:.2f} MB before, {len(out) / 1e6:.2f} MB now, {len(gzip.compress(out)) / 1e6:.2f} MB in gzip")


if __name__ == "__main__":
    main()
