"""Runs an ONNX graph as torch operations, so gradients reach the input sound.

  net = Net(path, outputs=["add_3997", "clamp_4"])
  logits, grid = net(x)          # x [N, samples], a torch tensor

Only the operations that BirdNET+ V3.0, BirdNET V2.4 and Perch 2.0 need. Whole
numbers (shapes, axes, indices) stay on the CPU and are folded as they come.
"""

import numpy as np
import onnx
import torch
import torch.nn.functional as F
from onnx import helper, numpy_helper

TYPES = {1: torch.float32, 6: torch.int32, 7: torch.int64, 9: torch.bool, 10: torch.float32, 11: torch.float64}


def ints(t):
    return [int(v) for v in t.reshape(-1).tolist()]


class Net:
    def __init__(self, path, outputs, device="cuda"):
        g = onnx.load(path).graph
        self.device = device
        self.input = [i.name for i in g.input if i.name not in {t.name for t in g.initializer}][0]
        self.const = {t.name: self.place(torch.from_numpy(numpy_helper.to_array(t).copy())) for t in g.initializer}
        self.outputs = outputs
        # Only the nodes the wanted outputs depend on.
        made_by = {o: n for n in g.node for o in n.output if o}
        need, stack = set(), list(outputs)
        while stack:
            n = made_by.get(stack.pop())
            if n is not None and id(n) not in need:
                need.add(id(n))
                stack += [i for i in n.input if i]
        self.nodes = [
            (n.op_type, list(n.input), list(n.output), {a.name: helper.get_attribute_value(a) for a in n.attribute})
            for n in g.node
            if id(n) in need
        ]
        missing = {op for op, *_ in self.nodes if not hasattr(self, "op_" + op)}
        if missing:
            raise NotImplementedError(sorted(missing))
        # A value is dropped after its last use, so a run holds only what backward needs.
        self.last = {}
        for k, (_, i, _, _) in enumerate(self.nodes):
            for name in i:
                self.last[name] = k

    def place(self, t):
        if t.dtype in (torch.float16, torch.float64):
            t = t.float()
        return t.to(self.device) if t.is_floating_point() else t

    def __call__(self, x):
        v = dict(self.const)
        v[self.input] = x
        for k, (op, i, o, a) in enumerate(self.nodes):
            r = getattr(self, "op_" + op)(*[v[n] if n else None for n in i], **a)
            for name, t in zip(o, r if isinstance(r, tuple) else (r,)):
                v[name] = t
            for n in i:
                if n and self.last[n] == k and n not in self.const and n not in self.outputs:
                    v.pop(n, None)
        return [v[n] for n in self.outputs]

    # ---- shapes and layout
    def op_Shape(self, x, start=0, end=None):
        return torch.tensor(list(x.shape)[start:end])

    def op_Constant(self, value=None, value_int=None, value_float=None, value_ints=None, value_floats=None):
        if value is not None:
            return self.place(torch.from_numpy(numpy_helper.to_array(value).copy()))
        for x in (value_int, value_float, value_ints, value_floats):
            if x is not None:
                return self.place(torch.tensor(x))

    def op_ConstantOfShape(self, s, value=None):
        fill = numpy_helper.to_array(value) if value is not None else np.zeros(1, np.float32)
        return self.place(torch.from_numpy(np.full(ints(s), fill[0])))

    def op_Reshape(self, x, s, allowzero=0):
        s = ints(s)
        if not allowzero:
            s = [x.shape[k] if d == 0 else d for k, d in enumerate(s)]
        return x.reshape(s)

    def op_Flatten(self, x, axis=1):
        return x.reshape(int(np.prod(x.shape[:axis])), -1)

    def op_Squeeze(self, x, axes=None):
        for d in sorted((d % x.ndim for d in ints(axes)), reverse=True) if axes is not None else []:
            x = x.squeeze(d)
        return x if axes is not None else x.squeeze()

    def op_Unsqueeze(self, x, axes):
        n = x.ndim + axes.numel()
        for d in sorted(d % n for d in ints(axes)):
            x = x.unsqueeze(d)
        return x

    def op_Transpose(self, x, perm=None):
        return x.permute(perm or list(range(x.ndim))[::-1])

    def op_Concat(self, *x, axis):
        return torch.cat(x, axis)

    def op_Expand(self, x, s):
        return x.expand(torch.broadcast_shapes(x.shape, ints(s)))

    def op_Tile(self, x, r):
        return x.repeat(ints(r))

    def op_Slice(self, x, start, end, axes=None, steps=None):
        start, end = ints(start), ints(end)
        axes = ints(axes) if axes is not None else list(range(len(start)))
        for s, e, d, st in zip(start, end, axes, ints(steps) if steps is not None else [1] * len(start)):
            if st < 0:
                n = x.shape[d]
                x = x.index_select(d, torch.tensor(range(n)[slice(s, None if e < -n else e, st)], device=x.device))
            else:
                x = x[(slice(None),) * (d % x.ndim) + (slice(s, e, st),)]
        return x

    def op_Split(self, x, split=None, axis=0, num_outputs=None):
        return tuple(x.split(ints(split) if split is not None else -(-x.shape[axis] // num_outputs), axis))

    def op_Gather(self, x, i, axis=0):
        i = torch.where(i < 0, i + x.shape[axis], i)
        r = x.index_select(axis, i.reshape(-1).to(x.device))
        axis %= x.ndim
        return r.reshape(x.shape[:axis] + i.shape + x.shape[axis + 1 :])

    def op_Range(self, a, b, d):
        return torch.arange(a.item(), b.item(), d.item())

    def op_Cast(self, x, to, saturate=None):
        t = x.to(TYPES[to])
        return self.place(t)

    def op_Identity(self, x):
        return x

    def op_Pad(self, x, pads, value=None, axes=None, mode=b"constant"):
        p, n = ints(pads), x.ndim
        ax = [d % n for d in ints(axes)] if axes is not None else list(range(n))
        full = [[0, 0] for _ in range(n)]
        for k, d in enumerate(ax):
            full[d] = [p[k], p[k + len(ax)]]
        while len(full) > 1 and full[0] == [0, 0]:  # torch pads from the last dimension
            full.pop(0)
        flat = [v for pair in reversed(full) for v in pair]
        if mode == b"constant":
            return F.pad(x, flat, value=float(value) if value is not None else 0.0)
        return F.pad(x, flat, mode={b"reflect": "reflect", b"edge": "replicate"}[mode])

    # ---- arithmetic
    @staticmethod
    def both(a, b):
        return (a.to(b.device), b) if a.device != b.device and b.is_cuda else (a, b.to(a.device))

    def op_Add(self, a, b):
        a, b = self.both(a, b)
        return a + b

    def op_Sub(self, a, b):
        a, b = self.both(a, b)
        return a - b

    def op_Mul(self, a, b):
        a, b = self.both(a, b)
        return a * b

    def op_Div(self, a, b):
        a, b = self.both(a, b)
        return a / b if a.is_floating_point() or b.is_floating_point() else torch.div(a, b, rounding_mode="trunc")

    def op_Pow(self, a, b):
        a, b = self.both(a, b)
        return a**b

    def op_Max(self, *x):
        r = x[0]
        for y in x[1:]:
            r = torch.maximum(*self.both(r, y))
        return r

    def op_Min(self, *x):
        r = x[0]
        for y in x[1:]:
            r = torch.minimum(*self.both(r, y))
        return r

    def op_Clip(self, x, lo=None, hi=None):
        return x.clamp(lo.item() if lo is not None else None, hi.item() if hi is not None else None)

    def op_MatMul(self, a, b):
        return a @ b

    def op_Gemm(self, a, b, c=None, alpha=1.0, beta=1.0, transA=0, transB=0):
        r = alpha * ((a.T if transA else a) @ (b.T if transB else b))
        return r if c is None else r + beta * c

    def op_Log(self, x):
        return x.log()

    def op_Exp(self, x):
        return x.exp()

    def op_Sqrt(self, x):
        return x.sqrt()

    def op_Abs(self, x):
        return x.abs()

    def op_Neg(self, x):
        return -x

    def op_Sigmoid(self, x):
        return x.sigmoid()

    def op_Relu(self, x):
        return x.relu()

    def op_Softmax(self, x, axis=-1):
        return x.softmax(axis)

    def reduce(self, f, x, axes, keepdims):
        return f(x, tuple(ints(axes)) if axes is not None else tuple(range(x.ndim)), bool(keepdims))

    def op_ReduceMean(self, x, axes=None, keepdims=1, noop_with_empty_axes=0):
        return self.reduce(lambda x, d, k: x.mean(d, keepdim=k), x, axes, keepdims)

    def op_ReduceSum(self, x, axes=None, keepdims=1, noop_with_empty_axes=0):
        return self.reduce(lambda x, d, k: x.sum(d, keepdim=k), x, axes, keepdims)

    def op_ReduceMax(self, x, axes=None, keepdims=1, noop_with_empty_axes=0):
        return self.reduce(lambda x, d, k: x.amax(d, keepdim=k), x, axes, keepdims)

    def op_ReduceL2(self, x, axes=None, keepdims=1, noop_with_empty_axes=0):
        return self.reduce(lambda x, d, k: x.square().sum(d, keepdim=k).sqrt(), x, axes, keepdims)

    def op_DFT(self, x, length=None, axis=1, inverse=0, onesided=0):
        """Of real sounds [..., n, 1] -> [..., n // 2 + 1, 2], as Perch 2.0 has it."""
        if inverse or not onesided or axis % x.ndim != x.ndim - 2 or x.shape[-1] != 1:
            raise NotImplementedError("DFT other than one-sided of real values")
        return torch.view_as_real(torch.fft.rfft(x[..., 0], None if length is None else int(length)))

    def op_ReduceMin(self, x, axes=None, keepdims=1, noop_with_empty_axes=0):
        return self.reduce(lambda x, d, k: x.amin(d, keepdim=k), x, axes, keepdims)

    # ---- layers
    @staticmethod
    def padding(x, k, s, d, pads, auto_pad):
        n = len(k)
        if auto_pad in (b"SAME_UPPER", b"SAME_LOWER"):
            pads = [0] * (2 * n)
            for j in range(n):
                size = x.shape[2 + j]
                t = max((-(-size // s[j]) - 1) * s[j] + (k[j] - 1) * d[j] + 1 - size, 0)
                pads[j], pads[j + n] = (t // 2, t - t // 2) if auto_pad == b"SAME_UPPER" else (t - t // 2, t // 2)
        pads = pads or [0] * (2 * n)
        return [p for j in reversed(range(n)) for p in (pads[j], pads[j + n])]

    def op_Conv(self, x, w, b=None, kernel_shape=None, strides=None, pads=None, dilations=None, group=1, auto_pad=b"NOTSET"):
        n = w.ndim - 2
        s, d = strides or [1] * n, dilations or [1] * n
        p = self.padding(x, w.shape[2:], s, d, pads, auto_pad)
        if any(p):
            x = F.pad(x, p)
        return (F.conv1d if n == 1 else F.conv2d)(x, w, b, s, 0, d, group)

    def pool(self, f, fill, x, kernel_shape, strides, pads, auto_pad):
        n = len(kernel_shape)
        s = strides or [1] * n
        p = self.padding(x, kernel_shape, s, [1] * n, pads, auto_pad)
        return f(F.pad(x, p, value=fill) if any(p) else x, kernel_shape, s)

    def op_MaxPool(self, x, kernel_shape, strides=None, pads=None, dilations=None, auto_pad=b"NOTSET", ceil_mode=0, storage_order=0):
        f = F.max_pool1d if len(kernel_shape) == 1 else F.max_pool2d
        return self.pool(f, float("-inf"), x, kernel_shape, strides, pads, auto_pad)

    def op_AveragePool(self, x, kernel_shape, strides=None, pads=None, dilations=None, auto_pad=b"NOTSET", ceil_mode=0, count_include_pad=0):
        if pads and any(pads) and not count_include_pad:
            raise NotImplementedError("AveragePool with padding left out of the count")
        f = F.avg_pool1d if len(kernel_shape) == 1 else F.avg_pool2d
        return self.pool(f, 0.0, x, kernel_shape, strides, pads, auto_pad)

    def op_GlobalAveragePool(self, x):
        return x.mean(tuple(range(2, x.ndim)), keepdim=True)

    def op_Resize(self, x, roi=None, scales=None, sizes=None, mode=b"nearest", coordinate_transformation_mode=b"half_pixel", nearest_mode=b"round_prefer_floor", **a):
        size = ints(sizes)[2:] if sizes is not None else [int(n * s) for n, s in zip(x.shape[2:], scales.tolist()[2:])]
        if size == list(x.shape[2:]):
            return x
        if mode == b"linear" and coordinate_transformation_mode in (b"half_pixel", b"pytorch_half_pixel"):
            return F.interpolate(x, size, mode={3: "linear", 4: "bilinear"}[x.ndim], align_corners=False)
        if mode == b"nearest" and coordinate_transformation_mode == b"asymmetric" and nearest_mode == b"floor":
            return F.interpolate(x, size, mode="nearest")
        raise NotImplementedError((mode, coordinate_transformation_mode, nearest_mode))
