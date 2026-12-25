"""Shared by the scripts here: audio reading and the four models.

Run them with ~/.cache/oversample-research/small-models/venv/bin/python (README.md
says what is in that folder)."""

import contextlib
import io
import os
import subprocess
import sys

import numpy as np

CACHE = os.path.expanduser("~/.cache/oversample-research/small-models")
MADE = os.path.join(CACHE, "made")
EXTRAS = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../../batchi-extras"))


def read(path, rate, start=0.0, dur=None):
    """Mono float32 at `rate`."""
    cmd = ["ffmpeg", "-v", "error", "-threads", "1", "-ss", str(start)]
    if dur:
        cmd += ["-t", str(dur)]
    cmd += ["-i", path, "-ac", "1", "-ar", str(rate), "-f", "f32le", "-"]
    out = subprocess.run(cmd, capture_output=True, check=True, stdin=subprocess.DEVNULL).stdout
    return np.frombuffer(out, np.float32).copy()


def ort_session(path_or_bytes, threads=2):
    import onnxruntime as ort

    o = ort.SessionOptions()
    o.intra_op_num_threads = threads
    o.log_severity_level = 3
    return ort.InferenceSession(path_or_bytes, o, providers=["CPUExecutionProvider"])


# ---- Basic Pitch: notes --------------------------------------------------

BP_RATE, BP_HOP, BP_WIN, BP_LAP = 22050, 256, 43844, 30
BP_FPS = BP_RATE / BP_HOP
_bp = None


def notes(x):
    """x at 22,050 Hz -> note [T, 88], start [T, 88], contour [T, 264]. Row 0 is
    A0 (MIDI note 21); a contour row is a third of a semitone. A frame is 256
    samples. Windows overlap by 30 frames, as in Spotify's inference.py, but
    each window is placed by its own start, so times don't drift."""
    global _bp
    if _bp is None:
        _bp = ort_session(f"{CACHE}/basic-pitch/nmp.onnx")
    half = BP_LAP // 2
    keep = 172 - BP_LAP
    x = np.concatenate([np.zeros(half * BP_HOP, np.float32), x])
    total = int(np.ceil((len(x) - half * BP_HOP) / BP_HOP))
    outs = []
    for at in range(0, total, keep):
        w = x[at * BP_HOP : at * BP_HOP + BP_WIN]
        w = np.pad(w, (0, BP_WIN - len(w)))
        r = _bp.run(
            ["StatefulPartitionedCall:1", "StatefulPartitionedCall:2", "StatefulPartitionedCall:0"],
            {"serving_default_input_2:0": w[None, :, None]},
        )
        outs.append([a[0, half:-half] for a in r])
    return tuple(np.concatenate([o[i] for o in outs])[:total] for i in range(3))


def note_list(note, start, onset=0.5, frame=0.3, least=11, gap=11):
    """Notes as (start frame, end frame, MIDI note, mean strength): a peak of
    `start`, held until `note` stays under `frame` for `gap` frames. The
    thresholds are Spotify's own. Their extra pass for notes without a clear
    start is left out."""
    T = len(note)
    s = start.copy()
    peak = np.zeros_like(s, bool)
    peak[1:-1] = (s[1:-1] > s[:-2]) & (s[1:-1] >= s[2:]) & (s[1:-1] >= onset)
    left = note.copy()
    out = []
    for t, p in sorted(zip(*np.nonzero(peak)), reverse=True):
        i, quiet = t + 1, 0
        while i < T - 1 and quiet < gap:
            quiet = quiet + 1 if left[i, p] < frame else 0
            i += 1
        i -= quiet
        if i - t <= least:
            continue
        out.append((int(t), int(i), int(p) + 21, float(note[t:i, p].mean())))
        left[t:i, p] = 0
        if p > 0:
            left[t:i, p - 1] = 0
        if p < 87:
            left[t:i, p + 1] = 0
    return sorted(out)


# ---- Beat This!, small: beats --------------------------------------------

BEAT_RATE, BEAT_FPS = 22050, 50
_beat = {}


def beats(x, device="cuda"):
    """x at 22,050 Hz -> logits of beat and of first beat, 50 a second."""
    if device not in _beat:
        sys.path.insert(0, f"{CACHE}/code/beat_this")
        from beat_this.inference import Audio2Frames

        _beat[device] = Audio2Frames(f"{CACHE}/beat-this/small0.ckpt", device)
    b, d = _beat[device](x, BEAT_RATE)
    return b.cpu().numpy(), d.cpu().numpy()


def beat_times(logits):
    """Peaks above 0 within +-70 ms, as the authors' own post-processing."""
    n = len(logits)
    out = [i for i in range(n) if logits[i] > 0 and logits[i] == logits[max(0, i - 3) : i + 4].max()]
    keep = []
    for i in out:
        if not keep or i - keep[-1] > 1:
            keep.append(i)
    return np.array(keep) / BEAT_FPS


# ---- EfficientAT mn04: 527 AudioSet classes and an embedding --------------

TAG_RATE = 32000
_tag = None


def tag_model(device="cuda"):
    global _tag
    if _tag is None:
        import torch

        here = os.getcwd()
        os.chdir(f"{CACHE}/code/efficientat")  # the authors' code reads a file by a relative path
        sys.path.insert(0, os.getcwd())
        from helpers.utils import labels
        from models.mn.model import get_model
        from models.preprocess import AugmentMelSTFT

        os.chdir(here)
        with contextlib.redirect_stdout(io.StringIO()):  # it prints the whole network
            m = get_model(width_mult=0.4, pretrained_name=None)
        m.load_state_dict(torch.load(f"{CACHE}/efficientat/mn04_as_mAP_432.pt", map_location="cpu", weights_only=True))
        mel = AugmentMelSTFT(n_mels=128, sr=TAG_RATE, win_length=800, hopsize=320)
        _tag = m.to(device).eval(), mel.to(device).eval(), labels, device
    return _tag


def tags(x):
    """x [N, samples] at 32 kHz -> confidences [N, 527], embedding [N, D]."""
    import torch

    m, mel, _, device = tag_model()
    with torch.no_grad():
        p, e = m(mel(torch.as_tensor(np.atleast_2d(x), device=device)).unsqueeze(1))
    p, e = torch.sigmoid(p.float()), e.float()
    n = len(np.atleast_2d(x))
    return p.reshape(n, -1).cpu().numpy(), e.reshape(n, -1).cpu().numpy()


# ---- Whisper tiny's encoder: 50 readings a second -------------------------

SP_RATE, SP_HOP, SP_FPS = 16000, 160, 50
SP_LAYERS = ["/Add_2_output_0"] + [f"/layers.{i}/Add_1_output_0" for i in range(4)]
_sp = None


def _mel_80():
    """Slaney mel filters, as Whisper's own (librosa's default)."""
    import torchaudio

    return torchaudio.functional.melscale_fbanks(201, 0.0, 8000.0, 80, SP_RATE, "slaney", "slaney").T


def log_mel(x, frames=3000):
    """Whisper's input: x at 16 kHz, padded with silence to 30 s."""
    import torch

    x = torch.as_tensor(np.pad(x[: frames * SP_HOP], (0, max(0, frames * SP_HOP - len(x)))))
    s = torch.stft(x, 400, SP_HOP, window=torch.hann_window(400), return_complex=True)[:, :-1].abs() ** 2
    m = torch.clamp(_mel_80() @ s, min=1e-10).log10()
    m = torch.maximum(m, m.max() - 8.0)
    return ((m + 4.0) / 4.0).numpy().astype(np.float32)


def speech(x):
    """x at 16 kHz, 30 s at most -> [5, T, 384]: what goes into the first layer
    and what comes out of each of the four, one row for each 20 ms."""
    global _sp
    if _sp is None:
        import onnx

        m = onnx.load(f"{CACHE}/whisper-tiny/encoder_model_int8.onnx")
        for n in SP_LAYERS:
            m.graph.output.append(onnx.helper.make_tensor_value_info(n, onnx.TensorProto.FLOAT, None))
        _sp = ort_session(m.SerializeToString(), 4)
    T = min(1500, int(np.ceil(len(x) / 320)))
    r = _sp.run(SP_LAYERS, {"input_features": log_mel(x)[None]})
    return np.stack([a[0, :T] for a in r])


# ---- charsiu's small Mandarin aligner: 100 readings a second ---------------

_zh = None


def speech_zh(x, layers=None):
    """x at 16 kHz -> the wanted tensors, [T, D] each, one row for each 10 ms.
    Without `layers`, the names of the tensors that can be asked for."""
    global _zh
    import onnx

    path = f"{CACHE}/charsiu-zh-tiny/model_quantized.onnx"
    if layers is None:
        m = onnx.load(path)
        return [o for n in m.graph.node if n.op_type == "Add" for o in n.output] + [o.name for o in m.graph.output]
    if _zh is None or _zh[0] != layers:
        m = onnx.load(path)
        have = {o.name for o in m.graph.output}
        for n in layers:
            if n not in have:
                m.graph.output.append(onnx.helper.make_tensor_value_info(n, onnx.TensorProto.FLOAT, None))
        _zh = layers, ort_session(m.SerializeToString(), 4)
    s = _zh[1]
    x = (x - x.mean()) / (x.std() + 1e-7)
    return [a[0] for a in s.run(layers, {s.get_inputs()[0].name: x[None].astype(np.float32)})]
