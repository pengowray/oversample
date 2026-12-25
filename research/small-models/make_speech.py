"""Speech whose sounds are known: espeak-ng says sentences in 7 languages with
different voices and gives the time of each speech sound.

  make_speech.py      made/speech/*.npz (x at 16 kHz, start of each sound in s,
                      its name) and a count of the names

espeak-ng is a formant synthesizer, so its speech is much more regular than a
person's. Real recordings have to be looked at as well.
"""

import ctypes
import glob
import os
from collections import Counter

import numpy as np

import lib

TEXTS = {
    "gmw/en": [
        "The quick brown fox jumps over the lazy dog, and then sleeps beside the warm fire.",
        "She sells sea shells by the sea shore, but nobody buys them in winter.",
        "How much wood would a woodchuck chuck if a woodchuck could chuck wood?",
        "Please put the big paper bag behind the kitchen door before you go.",
        "Many young men were singing along the narrow river this morning.",
        "Every evening the bats fly out of the old church tower and over the water.",
        "Thirty three thieves thought that they thrilled the throne throughout Thursday.",
        "Nobody knows when the measure of pleasure became a usual treasure.",
    ],
    "gmw/en-US": [
        "A large size in stockings is hard to sell, but we have plenty of them here.",
        "The boy was there when the sun rose, and he caught a fish in the pool.",
        "Four hours of steady work faced us, so we opened another can of beans.",
        "The fruit peel was cut in thick slices and thrown into the green bin.",
    ],
    "de": [
        "Die Fledermaus fliegt jede Nacht über den alten Friedhof und sucht nach Insekten.",
        "Zwischen den Bäumen hört man leise Schritte und ein seltsames Zischen.",
        "Heute Morgen kochte meine Großmutter eine süße Suppe für die Kinder.",
        "Der Zug nach München fährt pünktlich um zwölf Uhr vom Bahnhof ab.",
    ],
    "es": [
        "El perro corre por la calle mientras los niños juegan en el parque.",
        "Mañana vamos a comer pescado fresco cerca de la playa con mis hermanos.",
        "La guitarra vieja suena muy bien cuando la toca mi abuelo.",
        "Hace mucho calor y no queda agua en la botella verde.",
    ],
    "roa/fr": [
        "Le chat dort sur la chaise pendant que la pluie tombe sur le jardin.",
        "Nous avons mangé du pain et du fromage au bord de la rivière.",
        "Une chauve-souris vole au-dessus de la maison chaque soir.",
        "Je voudrais un bon vin blanc et deux verres propres, merci.",
    ],
    "it": [
        "La notte scorsa abbiamo visto molte stelle sopra le montagne.",
        "Gli studenti leggono un libro interessante nella biblioteca grande.",
        "Vorrei una tazza di caffè e un pezzo di torta al cioccolato.",
        "Il treno per Napoli parte dal binario sette tra dieci minuti.",
    ],
    "pl": [
        "Wczoraj wieczorem widzieliśmy nietoperza nad starym mostem.",
        "Moja siostra lubi czytać książki i pić gorącą herbatę.",
        "Dzieci bawią się w ogrodzie, a pies śpi pod drzewem.",
        "Szczęśliwy chłopiec szuka żółtej piłki w wysokiej trawie.",
    ],
    "sw": [
        "Watoto wanacheza mpira karibu na mto mkubwa kila siku.",
        "Mama anapika chakula kizuri kwa ajili ya wageni wetu.",
        "Popo huruka usiku na kutafuta matunda kwenye miti mirefu.",
        "Tafadhali nipe maji baridi kwa sababu jua ni kali sana.",
    ],
}
# espeak's voice variants: men, women, and two of another timbre.
VOICES = ["m1", "m3", "m7", "f1", "f2", "f4", "klatt", "croak"]


class Ident(ctypes.Union):
    _fields_ = [("number", ctypes.c_int), ("name", ctypes.c_char_p), ("string", ctypes.c_char * 8)]


class Event(ctypes.Structure):
    _fields_ = [
        ("type", ctypes.c_int), ("unique", ctypes.c_uint), ("text", ctypes.c_int), ("length", ctypes.c_int),
        ("audio", ctypes.c_int), ("sample", ctypes.c_int), ("user", ctypes.c_void_p), ("id", Ident),
    ]


CALLBACK = ctypes.CFUNCTYPE(ctypes.c_int, ctypes.POINTER(ctypes.c_short), ctypes.c_int, ctypes.POINTER(Event))
PHONEME, PHONEME_EVENTS, UTF8 = 7, 1, 1


def main():
    es = ctypes.CDLL("libespeak-ng.so.1")
    rate = es.espeak_Initialize(1, 0, None, PHONEME_EVENTS)
    sound, marks = [], []

    def got(wav, n, ev):
        if wav and n > 0:
            sound.append(np.ctypeslib.as_array(wav, (n,)).copy())
        i = 0
        while ev[i].type:
            if ev[i].type == PHONEME:
                marks.append((ev[i].sample / rate, ev[i].id.string.decode("utf8", "replace")))
            i += 1
        return 0

    cb = CALLBACK(got)
    es.espeak_SetSynthCallback(cb)
    out = f"{lib.MADE}/speech"
    os.makedirs(out, exist_ok=True)
    for f in glob.glob(f"{out}/*.npz"):
        os.remove(f)
    names, k = Counter(), 0
    import soxr

    for lang, texts in TEXTS.items():
        for i, t in enumerate(texts):
            for v in (VOICES[k % 8], VOICES[(k + 3) % 8]):
                sound.clear()
                marks.clear()
                assert es.espeak_SetVoiceByName(f"{lang}+{v}".encode()) == 0, (lang, v)
                es.espeak_SetParameter(1, 130 + 13 * (k % 5), 0)  # words a minute
                es.espeak_SetParameter(3, 35 + 9 * (k % 4), 0)  # pitch
                b = t.encode()
                es.espeak_Synth(b, len(b) + 1, 0, 1, 0, UTF8, None, None)
                es.espeak_Synchronize()
                x = soxr.resample(np.concatenate(sound).astype(np.float32) / 32768, rate, lib.SP_RATE)
                np.savez(f"{out}/{lang.split("/")[-1]}_{i}_{v}.npz", x=x, at=np.array([m[0] for m in marks]), name=np.array([m[1] for m in marks]))
                names.update(m[1] for m in marks)
                k += 1
    print(k, "sentences;", len(names), "names:", names.most_common())


main()
