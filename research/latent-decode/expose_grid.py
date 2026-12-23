"""Write a copy of the BirdNET+ V3.0 model that also outputs the grid its
embedding is averaged from.

The embedding is a generalised mean (power 6.64, so close to a maximum) of a
grid of 1,280 values x 7 frequency bands x 9 time steps for 3 s of sound: one
time step every 0.33 s. The grid is already computed on every run, so reading
it costs nothing extra.

  python -I expose_grid.py MODEL.onnx OUT.onnx

MODEL.onnx is BirdNET+_V3.0_Global_12K_FP16_pruned.onnx. The new output is
named "grid", float32 [N, 1280, 7, T], clipped to 1e-6..3.5 as the model does
before averaging. Needs onnx.
"""

import sys

import onnx
from onnx import TensorProto, helper


def main():
    model, out = sys.argv[1:]
    m = onnx.load(model)
    made_by = {o: n for n in m.graph.node for o in n.output}
    # embeddings <- Reshape <- Mul(max, mean) ; the max is taken of the grid.
    mul = made_by[made_by["embeddings"].input[0]]
    n = made_by[mul.input[0]]
    while n.op_type in ("ReduceMax", "Clip") and made_by[n.input[0]].op_type in ("ReduceMax", "Clip"):
        n = made_by[n.input[0]]
    grid = n.output[0]
    m.graph.node.append(helper.make_node("Identity", [grid], ["grid"]))
    m.graph.output.append(helper.make_tensor_value_info("grid", TensorProto.FLOAT, ["N", 1280, 7, "T"]))
    onnx.save(m, out)
    print(f"grid is {grid}")


if __name__ == "__main__":
    main()
