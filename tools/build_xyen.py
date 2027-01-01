#!/usr/bin/env python3
"""Build zero-copy read-only mobile English lexicon, SymSpell 1-delete index & bigram/trigram pack (`shared/dicts/xingyu_en.xyen`, format XYEN v1).

Sources (100% commercial-safe open source):
  - AOSP LatinIME `en_US_wordlist.combined.gz` (`Apache-2.0`): 160k mobile-calibrated English words, proper nouns & contractions.
  - Wolf Garbe SymSpell (`MIT`): `frequency_dictionary_en_82_765.txt` & `frequency_bigramdictionary_en_243_342.txt`.
"""

from __future__ import annotations

import argparse
import gzip
import math
import re
import struct
from collections import defaultdict
from pathlib import Path

FNV_OFFSET = 0xCBF29CE484222325
FNV_PRIME = 0x00000100000001B3
MASK64 = (1 << 64) - 1

# Essential mobile English contractions & high-value autocorrect shortcuts (matching native iOS English keyboard)
EN_SHORTCUTS: dict[str, str] = {
    "i": "I",
    "im": "I'm",
    "ive": "I've",
    "id": "I'd",
    "ill": "I'll",
    "dont": "don't",
    "doesnt": "doesn't",
    "didnt": "didn't",
    "cant": "can't",
    "wont": "won't",
    "wouldnt": "wouldn't",
    "couldnt": "couldn't",
    "shouldnt": "shouldn't",
    "isnt": "isn't",
    "arent": "aren't",
    "wasnt": "wasn't",
    "werent": "weren't",
    "havent": "haven't",
    "hasnt": "hasn't",
    "hadnt": "hadn't",
    "thats": "that's",
    "whats": "what's",
    "heres": "here's",
    "theres": "there's",
    "wheres": "where's",
    "whos": "who's",
    "hows": "how's",
    "whens": "when's",
    "whys": "why's",
    "lets": "let's",
    "youre": "you're",
    "youve": "you've",
    "youll": "you'll",
    "youd": "you'd",
    "theyre": "they're",
    "theyve": "they've",
    "theyll": "they'll",
    "theyd": "they'd",
    "weve": "we've",
    "hes": "he's",
    "shes": "she's",
    "itll": "it'll",
    "itd": "it'd",
    "aint": "ain't",
    "yall": "y'all",
    "maam": "ma'am",
    "oclock": "o'clock",
    "mustnt": "mustn't",
    "neednt": "needn't",
    "mightnt": "mightn't",
    # High-frequency classic English typos
    "teh": "the",
    "hte": "the",
    "adn": "and",
    "nad": "and",
    "taht": "that",
    "thta": "that",
    "thier": "their",
    "recieve": "receive",
    "recieved": "received",
    "beleive": "believe",
    "acheive": "achieve",
    "freind": "friend",
    "freinds": "friends",
    "wierd": "weird",
    "definately": "definitely",
    "definetely": "definitely",
    "definatly": "definitely",
    "seperate": "separate",
    "seperated": "separated",
    "occured": "occurred",
    "occuring": "occurring",
    "untill": "until",
    "tomorow": "tomorrow",
    "tommorow": "tomorrow",
    "tomorrw": "tomorrow",
    "becuase": "because",
    "beacuse": "because",
    "bcuz": "because",
    "goverment": "government",
    "enviroment": "environment",
    "accomodate": "accommodate",
    "adress": "address",
    "alot": "a lot",
    "apparentely": "apparently",
    "arguement": "argument",
    "basicly": "basically",
    "begining": "beginning",
    "buisness": "business",
    "calender": "calendar",
    "catagory": "category",
    "cemetary": "cemetery",
    "collegue": "colleague",
    "comming": "coming",
    "commitee": "committee",
    "completly": "completely",
    "concious": "conscious",
    "curiousity": "curiosity",
    "disapear": "disappear",
    "disapoint": "disappoint",
    "embarass": "embarrass",
    "existance": "existence",
    "familar": "familiar",
    "finaly": "finally",
    "florescent": "fluorescent",
    "foriegn": "foreign",
    "fourty": "forty",
    "foward": "forward",
    "futher": "further",
    "grammer": "grammar",
    "gaurd": "guard",
    "happend": "happened",
    "harrass": "harass",
    "humourous": "humorous",
    "immediatly": "immediately",
    "independant": "independent",
    "intresting": "interesting",
    "knowlege": "knowledge",
    "liason": "liaison",
    "libary": "library",
    "lisence": "license",
    "maintainance": "maintenance",
    "millenium": "millennium",
    "mispell": "misspell",
    "neccessary": "necessary",
    "necesary": "necessary",
    "noticable": "noticeable",
    "ocasion": "occasion",
    "occassion": "occasion",
    "parliment": "parliament",
    "persistant": "persistent",
    "posession": "possession",
    "prefered": "preferred",
    "priviledge": "privilege",
    "profesional": "professional",
    "publically": "publicly",
    "realy": "really",
    "recomend": "recommend",
    "reccomend": "recommend",
    "refered": "referred",
    "religous": "religious",
    "rember": "remember",
    "remeber": "remember",
    "repitition": "repetition",
    "rythm": "rhythm",
    "schedual": "schedule",
    "scedule": "schedule",
    "sence": "sense",
    "seige": "siege",
    "similer": "similar",
    "speach": "speech",
    "succesful": "successful",
    "suprise": "surprise",
    "temperture": "temperature",
    "tendancy": "tendency",
    "therefor": "therefore",
    "threshhold": "threshold",
    "tounge": "tongue",
    "truely": "truly",
    "unfortunatly": "unfortunately",
    "usally": "usually",
    "vaccum": "vacuum",
    "vehical": "vehicle",
    "visable": "visible",
    "wether": "whether",
    "wich": "which",
    "whcih": "which",
    "wihch": "which",
    "withing": "within",
    "writting": "writing",
    "yuo": "you",
    "yuor": "your",
    "waht": "what",
    "whta": "what",
    "hwat": "what",
    "jsut": "just",
    "jstu": "just",
    "abuot": "about",
    "abotu": "about",
    "thsi": "this",
    "htis": "this",
    "tihs": "this",
    "form": "from",  # note: skipped if valid word! We only insert non-words below!
    "fo": "of",
    "ot": "to",
    "ni": "in",
    "ti": "it",
    "si": "is",
    "wiht": "with",
    "wtih": "with",
    "woudl": "would",
    "wuold": "would",
    "coudl": "could",
    "shoudl": "should",
    "ahve": "have",
    "hvae": "have",
    "haev": "have",
    "thnak": "thank",
    "thnaks": "thanks",
    "thx": "thanks",
    "pls": "please",
    "plz": "please",
    "pkease": "please",
    "pleaes": "please",
    "helo": "hello",
    "hellp": "hello",
    "wrold": "world",
    "problme": "problem",
    "beutiful": "beautiful",
    "beautifull": "beautiful",
    "diffrent": "different",
    "diffirent": "different",
    "importnat": "important",
    "improtant": "important",
    "peopel": "people",
    "poeple": "people",
    "knwo": "know",
    "konw": "know",
    "thnik": "think",
    "htink": "think",
    "tihnk": "think",
    "alwasy": "always",
    "alwyas": "always",
    "somthing": "something",
    "sometihng": "something",
    "everythign": "everything",
    "anythign": "anything",
    "nothign": "nothing",
    "mornign": "morning",
    "evenign": "evening",
    "tonite": "tonight",
    "tonigth": "tonight",
    "goign": "going",
    "doign": "doing",
    "beign": "being",
    "havign": "having",
    "makign": "making",
    "workign": "working",
    "meetign": "meeting",
    "lookign": "looking",
    "waitign": "waiting",
    "communcation": "communication",
    "informaiton": "information",
    "developemnt": "development",
    "enviornment": "environment",
    "managment": "management",
    "expeirence": "experience",
    "expereince": "experience",
    "availabe": "available",
    "availble": "available",
    "posible": "possible",
    "possilbe": "possible",
    "probaby": "probably",
    "probaly": "probably",
    "acutally": "actually",
    "actualy": "actually",
    "espcially": "especially",
    "especailly": "especially",
    "usuaully": "usually",
    "repsonse": "response",
    "messgae": "message",
    "mesage": "message",
    "questoin": "question",
    "qustion": "question",
    "answre": "answer",
    "anser": "answer",
    "minuet": "minute",
    "minuts": "minutes",
    "secodn": "second",
    "seocnd": "second",
    "todya": "today",
    "toady": "today",
    "yesterady": "yesterday",
    "yestarday": "yesterday",
    "wekend": "weekend",
    "wekeend": "weekend",
    "monda": "Monday",
    "teusday": "Tuesday",
    "wedensday": "Wednesday",
    "wensday": "Wednesday",
    "thurdsay": "Thursday",
    "firday": "Friday",
    "satruday": "Saturday",
    "sunda": "Sunday",
    "iphone": "iPhone",
    "ipad": "iPad",
    "ipados": "iPadOS",
    "macos": "macOS",
    "ios": "iOS",
    "github": "GitHub",
    "chatgpt": "ChatGPT",
    "openai": "OpenAI",
    "typescript": "TypeScript",
    "javascript": "JavaScript",
    "youtube": "YouTube",
    "whatsapp": "WhatsApp",
    "linkedin": "LinkedIn",
    "tiktok": "TikTok",
    "wifi": "Wi-Fi",
}

# Remove any shortcut whose key is itself a valid common English word (e.g. "form", "toady", "minuet")!
SAFE_SKIP_REAL_WORDS = {"form", "toady", "minuet", "well", "were", "its", "hell", "shell", "wed"}

# High-value 2-word English trigram continuations (matches native iOS/Gboard contextual prediction!)
EN_TRIGRAMS: dict[str, list[str]] = {
    "how are": ["you", "we", "they", "things"],
    "how is": ["it", "your", "everything", "that"],
    "how was": ["your", "it", "the", "that"],
    "what are": ["you", "the", "we", "they"],
    "what is": ["your", "the", "it", "going"],
    "what do": ["you", "we", "they"],
    "where are": ["you", "we", "they"],
    "when are": ["you", "we", "they"],
    "who is": ["it", "this", "that", "going"],
    "see you": ["soon", "tomorrow", "later", "then", "there"],
    "talk to": ["you", "me", "him", "her", "them"],
    "thank you": ["so", "very", "for", "again"],
    "thanks for": ["the", "your", "letting", "sending", "helping"],
    "thanks so": ["much"],
    "you are": ["welcome", "so", "not", "the", "right"],
    "you're": ["welcome", "so", "right", "not"],
    "looking forward": ["to"],
    "forward to": ["seeing", "hearing", "working", "it", "the"],
    "let me": ["know", "see", "check", "help", "try"],
    "please let": ["me", "us", "know"],
    "i am": ["not", "going", "so", "sorry", "sure", "in"],
    "i'm": ["not", "going", "sorry", "sure", "on", "so"],
    "i have": ["a", "to", "been", "not", "some"],
    "i've": ["been", "got", "never", "had", "already"],
    "i will": ["be", "let", "send", "check", "get"],
    "i'll": ["be", "let", "send", "check", "get", "see"],
    "i would": ["like", "love", "be", "appreciate", "say"],
    "i'd": ["like", "love", "be", "rather"],
    "i can": ["do", "help", "be", "send", "make"],
    "i can't": ["wait", "believe", "make", "find", "do"],
    "i don't": ["know", "think", "have", "want", "mind"],
    "i didn't": ["know", "get", "see", "have", "mean"],
    "i think": ["it", "we", "that", "so", "it's"],
    "i know": ["that", "it", "what", "you", "how"],
    "i hope": ["you", "so", "it", "everything", "that"],
    "i just": ["wanted", "got", "sent", "saw", "finished"],
    "i need": ["to", "a", "some", "your", "help"],
    "i want": ["to", "you", "a", "it", "that"],
    "do you": ["want", "have", "know", "think", "need"],
    "can you": ["please", "send", "help", "let", "check"],
    "could you": ["please", "send", "help", "let", "check"],
    "would you": ["like", "mind", "be", "please"],
    "will you": ["be", "come", "have", "go"],
    "are you": ["going", "free", "sure", "ready", "still"],
    "have you": ["been", "seen", "heard", "had", "tried"],
    "on my": ["way", "own", "phone", "mind"],
    "my way": ["home", "there", "now", "to"],
    "at the": ["moment", "same", "end", "office", "time"],
    "in the": ["morning", "afternoon", "evening", "future", "world", "meantime"],
    "for the": ["first", "next", "rest", "best", "update"],
    "of the": ["day", "year", "week", "world", "time"],
    "to the": ["office", "store", "airport", "point", "next"],
    "by the": ["way", "time", "end"],
    "as soon": ["as"],
    "soon as": ["possible", "you", "I", "we"],
    "make sure": ["to", "you", "that", "it", "we"],
    "sounds good": ["to", "thanks"],
    "no problem": ["at", "thanks"],
    "have a": ["great", "good", "nice", "wonderful", "safe"],
    "good morning": ["everyone", "how", "hope"],
    "happy to": ["help", "hear", "see", "do"],
    "nice to": ["meet", "see", "hear", "have"],
    "going to": ["be", "do", "go", "have", "take", "get"],
    "want to": ["go", "be", "see", "do", "know", "get"],
    "need to": ["be", "do", "get", "go", "check", "know"],
    "trying to": ["get", "figure", "find", "make", "do"],
    "used to": ["be", "have", "do", "go"],
    "able to": ["get", "make", "do", "go", "see"],
    "get back": ["to", "home", "in", "on"],
    "back to": ["you", "work", "me", "the", "home"],
    "it is": ["a", "not", "the", "so", "going"],
    "it was": ["a", "so", "really", "great", "good"],
    "this is": ["a", "the", "so", "great", "awesome"],
    "that is": ["a", "so", "great", "true", "why"],
    "that would": ["be", "make", "work"],
    "would be": ["great", "awesome", "nice", "good", "better"],
    "will be": ["there", "back", "able", "ready", "here"],
    "there is": ["a", "no", "nothing", "something"],
    "there are": ["a", "so", "many", "some", "no"],
    "a lot": ["of", "better", "more"],
    "right now": ["and", "so", "but", "if"],
    "just let": ["me", "us", "him", "her"],
    "sorry for": ["the", "being", "missing", "that"],
    "sorry to": ["hear", "bother", "keep", "miss"],
    "excuse me": ["for", "but"],
    "of course": ["you", "I", "it", "not"],
    "be right": ["back", "there", "here"],
    "right back": ["to", "in", "at"],
    "on the": ["way", "other", "same", "phone", "table", "right"],
    "to be": ["honest", "fair", "sure", "able", "there", "in"],
    "one of": ["the", "my", "our", "those", "them"],
    "some of": ["the", "my", "us", "them", "these"],
    "most of": ["the", "us", "them", "my", "time"],
    "all of": ["the", "us", "them", "you", "my"],
    "a few": ["minutes", "days", "weeks", "hours", "more", "things"],
    "a little": ["bit", "more", "while", "late", "too"],
    "a bit": ["more", "late", "too", "better", "busy"],
    "kind of": ["like", "weird", "cool", "hard", "busy"],
    "out of": ["the", "town", "office", "time", "here"],
    "because of": ["the", "that", "this", "you"],
    "what about": ["you", "the", "this", "that", "tomorrow"],
    "how about": ["you", "we", "this", "tomorrow", "meeting"],
    "no worries": ["at", "I", "we", "take"],
    "take care": ["of", "and", "see"],
    "good luck": ["with", "on", "to", "tomorrow"],
    "happy birthday": ["to", "hope", "have"],
    "happy new": ["year"],
    "in touch": ["with", "soon", "and"],
    "keep in": ["touch", "mind"],
    "get well": ["soon"],
    "love you": ["so", "too", "more"],
    "miss you": ["so", "too", "guys"],
    "hope you": ["have", "are", "get", "had", "can"],
    "wish you": ["a", "all", "the", "luck"],
    "next week": ["and", "to", "if", "for"],
    "this week": ["and", "to", "is", "for"],
    "last week": ["and", "I", "we", "was"],
    "this morning": ["and", "I", "we", "to"],
    "last night": ["and", "I", "we", "was"],
    "every day": ["and", "is", "I", "for"],
    "on time": ["for", "today", "and"],
    "at all": ["times", "and", "if"],
    "for sure": ["I", "we", "let"],
    "all good": ["no", "thanks", "see"],
    "do not": ["know", "have", "want", "think", "worry", "forget"],
    "did not": ["know", "get", "see", "have", "work"],
    "does not": ["work", "matter", "have", "make", "seem"],
    "will not": ["be", "have", "work", "let"],
    "is not": ["a", "the", "working", "available", "ready"],
    "are not": ["going", "available", "ready", "sure"],
    "would like": ["to", "a", "some", "your"],
    "have been": ["working", "trying", "waiting", "looking", "very"],
    "have to": ["go", "be", "do", "work", "get", "check"],
    "got to": ["go", "be", "get", "do"],
    "ready to": ["go", "start", "help", "meet", "ship"],
    "time to": ["go", "get", "start", "meet", "eat", "sleep"],
    "way to": ["go", "get", "do", "make", "fix"],
}

MODERN_TECH_WORDS: list[tuple[str, int]] = [
    ("iPhone", 215), ("iPad", 205), ("iPadOS", 170), ("macOS", 195), ("iOS", 210),
    ("Android", 210), ("Windows", 210), ("Linux", 200), ("GitHub", 205), ("Git", 195),
    ("Rust", 195), ("Python", 205), ("TypeScript", 195), ("JavaScript", 200), ("Swift", 195),
    ("Kotlin", 190), ("Docker", 195), ("Kubernetes", 185), ("ChatGPT", 205), ("OpenAI", 195),
    ("Claude", 190), ("Gemini", 195), ("Ollama", 175), ("YouTube", 215), ("WhatsApp", 205),
    ("Instagram", 205), ("TikTok", 200), ("LinkedIn", 195), ("Spotify", 195), ("Netflix", 205),
    ("Google", 220), ("Apple", 218), ("Microsoft", 212), ("Amazon", 212), ("Tesla", 200),
    ("Wi-Fi", 200), ("Bluetooth", 195), ("USB", 195), ("API", 205), ("SDK", 190),
    ("AI", 218), ("LLM", 185), ("GPU", 195), ("CPU", 195), ("SSD", 190),
    ("PDF", 200), ("JSON", 195), ("HTML", 195), ("CSS", 195), ("SQL", 195),
    ("HTTP", 195), ("HTTPS", 195), ("URL", 200), ("VPN", 195), ("SSH", 190),
    ("OK", 215), ("okay", 215), ("yeah", 212), ("yep", 198), ("nope", 196),
    ("gonna", 205), ("wanna", 202), ("gotta", 198), ("kinda", 190), ("sorta", 185),
    ("awesome", 208), ("amazing", 208), ("literally", 204), ("definitely", 208),
    ("tomorrow", 215), ("tonight", 212), ("weekend", 210), ("schedule", 205),
    ("meeting", 212), ("project", 212), ("update", 210), ("release", 205),
    ("keyboard", 205), ("typing", 200), ("autocorrect", 190), ("prediction", 195),
    ("emoji", 198), ("selfie", 190), ("podcast", 195), ("screenshot", 198),
    ("playlist", 195), ("download", 205), ("upload", 200), ("sync", 198),
    ("offline", 200), ("online", 210), ("privacy", 205), ("encryption", 192),
    ("password", 205), ("email", 215), ("website", 210), ("app", 215), ("apps", 208),
    ("I", 250), ("I'm", 232), ("I've", 220), ("I'd", 214), ("I'll", 218),
    ("don't", 232), ("can't", 226), ("won't", 220), ("didn't", 222), ("doesn't", 218),
    ("isn't", 216), ("aren't", 212), ("wasn't", 214), ("weren't", 208), ("haven't", 214),
    ("hasn't", 208), ("hadn't", 206), ("wouldn't", 214), ("couldn't", 214), ("shouldn't", 212),
    ("that's", 226), ("what's", 220), ("here's", 214), ("there's", 218), ("where's", 208),
    ("who's", 208), ("how's", 208), ("let's", 220), ("it's", 230), ("he's", 218),
    ("she's", 216), ("we're", 218), ("we've", 214), ("we'll", 214), ("we'd", 206),
    ("you're", 224), ("you've", 214), ("you'll", 214), ("you'd", 208),
    ("they're", 220), ("they've", 212), ("they'll", 212), ("they'd", 206),
    ("ain't", 198), ("y'all", 198), ("o'clock", 195), ("ma'am", 190),
]

VALID_EN_RE = re.compile(r"^[A-Za-z][A-Za-z'\-]{0,31}$")


def fnv1a_64(data: bytes) -> int:
    h = FNV_OFFSET
    for b in data:
        h ^= b
        h = (h * FNV_PRIME) & MASK64
    return h


class StringPool:
    def __init__(self) -> None:
        self.buf = bytearray()
        self.cache: dict[bytes, tuple[int, int]] = {}

    def intern(self, s: str) -> tuple[int, int]:
        b = s.encode("utf-8")
        hit = self.cache.get(b)
        if hit is not None:
            return hit
        off = len(self.buf)
        self.buf.extend(b)
        res = (off, len(b))
        self.cache[b] = res
        return res


def build_xyen(en_dir: Path, out_path: Path) -> None:
    aosp_path = en_dir / "en_US_wordlist.combined.gz"
    sym_unigram = en_dir / "frequency_dictionary_en_82_765.txt"
    sym_bigram = en_dir / "frequency_bigramdictionary_en_243_342.txt"

    # 1. Parse AOSP LatinIME en_US_wordlist.combined.gz (160k words, f in 1..255)
    # Map lower -> (display_word, aosp_freq, is_not_a_word)
    word_map: dict[str, list] = {}
    aosp_shortcuts: dict[str, str] = {}
    cur_word = None
    with gzip.open(aosp_path, "rt", encoding="utf-8") as f:
        for line in f:
            line = line.strip()
            if line.startswith("word="):
                parts = dict(kv.split("=", 1) for kv in line.split(",") if "=" in kv)
                w = parts.get("word", "").strip()
                freq = int(parts.get("f", "0") or "0")
                flags = parts.get("flags", "")
                not_a_word = "not_a_word" in flags or "possibly_offensive" in flags
                cur_word = w
                if not w or not VALID_EN_RE.match(w) or not_a_word or freq <= 0:
                    continue
                low = w.lower()
                # Prefer lowercased display unless AOSP says it's capitalized/proper (like "Monday", "America", "I'm")
                if low not in word_map or freq > word_map[low][1]:
                    word_map[low] = [w, float(freq), 0.0]
            elif line.startswith("shortcut=") and cur_word:
                parts = dict(kv.split("=", 1) for kv in line.split(",") if "=" in kv)
                sc = parts.get("shortcut", "").strip()
                if sc and VALID_EN_RE.match(sc) and cur_word.lower() not in SAFE_SKIP_REAL_WORDS:
                    aosp_shortcuts[cur_word.lower()] = sc

    print(f"[build_xyen] AOSP words={len(word_map)}, aosp_shortcuts={len(aosp_shortcuts)}")

    # 2. Fuse SymSpell MIT real corpus unigram counts (82,765 words)
    max_sym_ln = 1.0
    sym_counts: dict[str, float] = {}
    with open(sym_unigram, "r", encoding="utf-8") as f:
        for line in f:
            sp = line.strip().split()
            if len(sp) != 2:
                continue
            w, c = sp[0].lower(), int(sp[1])
            if not VALID_EN_RE.match(w) or c <= 0:
                continue
            ln_c = math.log(c + 1.0)
            sym_counts[w] = ln_c
            if ln_c > max_sym_ln:
                max_sym_ln = ln_c

    for low, ln_c in sym_counts.items():
        if low in word_map:
            word_map[low][2] = ln_c
        elif ln_c >= 12.0:
            word_map[low] = [low, 40.0, ln_c]

    # 3. Apply curated modern tech/contractions & proper casing
    for disp, boost in MODERN_TECH_WORDS:
        low = disp.lower()
        cur_sym = sym_counts.get(low, max_sym_ln * 0.65)
        if low in word_map:
            word_map[low][0] = disp
            word_map[low][1] = max(word_map[low][1], float(boost))
            word_map[low][2] = max(word_map[low][2], cur_sym)
        else:
            word_map[low] = [disp, float(boost), cur_sym]

    # Compute unified score (0..65535) combining AOSP mobile frequency & real corpus log-frequency
    scored: list[tuple[str, str, int, int]] = []
    for low, (disp, aosp_f, sym_ln) in word_map.items():
        # Filter noisy single-letter non-words except "a" and "I"
        if len(low) == 1 and low not in ("a", "i"):
            continue
        # Combine AOSP f (0..255) + SymSpell log count (0..24)
        norm_aosp = min(aosp_f / 255.0, 1.0)
        norm_sym = min(sym_ln / max_sym_ln, 1.0)
        # Words present in BOTH AOSP & SymSpell (or contractions with apostrophe) get real frequency priority
        if sym_ln > 0.0:
            score_01 = 0.62 * norm_aosp + 0.38 * norm_sym
        elif "'" in disp or disp[0].isupper():
            score_01 = 0.88 * norm_aosp
        else:
            score_01 = 0.72 * norm_aosp
        q16 = max(1, min(65535, int(round(score_01 * 65535.0))))
        flags = 0
        if any("A" <= ch <= "Z" for ch in disp):
            flags |= 1
        if "'" in disp:
            flags |= 2
        scored.append((low, disp, flags, q16))

    # Keep top 120,000 English words by score, then sort lexicographically by ASCII lowercase!
    scored.sort(key=lambda x: (-x[3], x[0]))
    top_words = scored[:120000]
    # Mark top 25,000 as common_top (flag bit 2)
    top25k_set = {x[0] for x in top_words[:25000]}
    top_words.sort(key=lambda x: x[0])

    pool = StringPool()
    word_idx_by_lower: dict[str, int] = {}
    word_recs: list[tuple[int, int, int, int]] = []
    for idx, (low, disp, flags, q16) in enumerate(top_words):
        if low in top25k_set:
            flags |= 4
        w_off, w_len = pool.intern(disp)
        word_recs.append((w_off, w_len, flags, q16))
        word_idx_by_lower[low] = idx

    print(f"[build_xyen] Kept {len(word_recs)} sorted English words")

    # 4. Build Shortcuts table (curated + AOSP shortcuts, never overriding common real words!)
    sc_pairs: dict[int, int] = {}
    merged_sc = dict(aosp_shortcuts)
    merged_sc.update(EN_SHORTCUTS)
    for raw_k, target_w in merged_sc.items():
        k = raw_k.lower()
        if k in SAFE_SKIP_REAL_WORDS:
            continue
        t_idx = word_idx_by_lower.get(target_w.lower())
        if t_idx is None:
            continue
        # Allow contraction shortcuts (like "im" -> "I'm", "dont" -> "don't", "id" -> "I'd", "ill" -> "I'll")
        # and non-word typo shortcuts; skip if `k` is a top-5000 real word that isn't a curated contraction!
        if k in word_idx_by_lower and k not in EN_SHORTCUTS:
            continue
        sc_pairs[fnv1a_64(k.encode("ascii"))] = t_idx
    sc_recs = sorted(sc_pairs.items(), key=lambda x: x[0])
    print(f"[build_xyen] Contraction & typo shortcuts: {len(sc_recs)}")

    # 5. Build SymSpell 1-delete inverted index over top 32,000 English words (len 3..16)
    # Cap postings per delete key to top 8 highest-frequency words so lookup is strictly O(1)!
    del_buckets: dict[int, list[tuple[int, int]]] = defaultdict(list)
    sym_vocab = [x for x in scored[:32000] if x[0] in word_idx_by_lower]
    for low, disp, flags, q16 in sym_vocab:
        # Index pure alpha/apostrophe forms (also strip apostrophe for contraction recovery!)
        clean = low.replace("'", "")
        if len(clean) < 3 or len(clean) > 16:
            continue
        widx = word_idx_by_lower[low]
        seen_d = set()
        for pos in range(len(clean)):
            d = clean[:pos] + clean[pos + 1 :]
            if d in seen_d:
                continue
            seen_d.add(d)
            dh = fnv1a_64(d.encode("ascii"))
            del_buckets[dh].append((q16, widx))

    del_recs: list[tuple[int, int]] = []
    for dh in sorted(del_buckets.keys()):
        lst = del_buckets[dh]
        lst.sort(key=lambda x: -x[0])
        seen_w = set()
        kept = 0
        for _, widx in lst:
            if widx in seen_w:
                continue
            seen_w.add(widx)
            del_recs.append((dh, widx))
            kept += 1
            if kept >= 10:
                break
    print(f"[build_xyen] SymSpell 1-delete index entries: {len(del_recs)} ({len(del_recs)*12/1024/1024:.2f} MB)")

    # 6. Build English Bigram Next-Word table from SymSpell 243k MIT bigrams (keep top 10 next words per prev word!)
    bg_by_prev: dict[str, list[tuple[int, int]]] = defaultdict(list)
    max_bg_ln = 1.0
    raw_bg: list[tuple[str, int, float]] = []
    with open(sym_bigram, "r", encoding="utf-8") as f:
        for line in f:
            sp = line.strip().split()
            if len(sp) != 3:
                continue
            w1, w2, c_s = sp[0].lower(), sp[1].lower(), sp[2]
            c = int(c_s)
            if c < 20:
                continue
            idx2 = word_idx_by_lower.get(w2)
            if idx2 is None:
                continue
            if w1 not in word_idx_by_lower:
                continue
            ln_c = math.log(c + 1.0)
            if ln_c > max_bg_ln:
                max_bg_ln = ln_c
            raw_bg.append((w1, idx2, ln_c))

    for w1, idx2, ln_c in raw_bg:
        q16 = max(1, min(65535, int(round((ln_c / max_bg_ln) * 65535.0))))
        bg_by_prev[w1].append((q16, idx2))

    # Also add essential contraction bigrams (since SymSpell splits contractions like "don't" -> "don t")
    extra_bg: dict[str, list[str]] = {
        "i'm": ["not", "going", "sorry", "sure", "so", "on", "just", "here"],
        "i've": ["been", "got", "never", "had", "already", "seen"],
        "i'll": ["be", "let", "send", "check", "get", "see", "do"],
        "i'd": ["like", "love", "be", "rather", "prefer"],
        "don't": ["know", "think", "have", "want", "worry", "mind", "forget", "like"],
        "can't": ["wait", "believe", "make", "find", "do", "help", "seem"],
        "won't": ["be", "have", "work", "let", "do", "take"],
        "didn't": ["know", "get", "see", "have", "mean", "work", "want"],
        "doesn't": ["work", "matter", "make", "have", "seem", "look"],
        "isn't": ["it", "that", "working", "available", "ready", "true"],
        "aren't": ["you", "we", "they", "there", "sure"],
        "that's": ["a", "great", "good", "why", "what", "awesome", "true", "fine"],
        "what's": ["up", "the", "going", "your", "new", "happening"],
        "it's": ["a", "not", "been", "going", "so", "really", "great", "good"],
        "let's": ["go", "do", "see", "get", "meet", "talk", "try", "make"],
        "you're": ["welcome", "so", "right", "not", "going", "doing"],
        "we're": ["going", "not", "doing", "still", "ready", "working"],
        "they're": ["not", "going", "all", "still", "really"],
        "there's": ["a", "no", "nothing", "something", "still"],
        "here's": ["the", "a", "my", "what", "your"],
        "thank": ["you", "god", "goodness"],
        "thanks": ["for", "so", "again", "a"],
        "please": ["let", "send", "check", "confirm", "help", "note"],
        "hello": ["everyone", "there", "world", "how"],
        "hey": ["there", "everyone", "how", "man"],
        "hi": ["there", "everyone", "how", "all"],
        "good": ["morning", "afternoon", "evening", "night", "luck", "idea", "job", "time"],
        "happy": ["birthday", "to", "new", "holidays", "friday"],
        "looking": ["forward", "for", "at", "good", "great"],
        "sounds": ["good", "great", "like", "awesome"],
        "see": ["you", "if", "what", "how", "the", "it"],
        "let": ["me", "us", "him", "her", "them", "you"],
    }
    for w1, nexts in extra_bg.items():
        for rank, w2 in enumerate(nexts):
            idx2 = word_idx_by_lower.get(w2.lower())
            if idx2 is not None:
                bg_by_prev[w1].append((65500 - rank * 800, idx2))

    bg_recs: list[tuple[int, int, int]] = []
    for w1, lst in bg_by_prev.items():
        h1 = fnv1a_64(w1.encode("ascii"))
        lst.sort(key=lambda x: -x[0])
        seen_n = set()
        kept = 0
        for q16, idx2 in lst:
            if idx2 in seen_n:
                continue
            seen_n.add(idx2)
            bg_recs.append((h1, idx2, q16))
            kept += 1
            if kept >= 10:
                break
    bg_recs.sort(key=lambda x: (x[0], -x[2]))
    print(f"[build_xyen] English bigram entries: {len(bg_recs)} ({len(bg_recs)*14/1024/1024:.2f} MB)")

    # 7. Build English Trigram table
    tri_map: dict[int, tuple[int, int]] = {}
    for ctx, nexts in EN_TRIGRAMS.items():
        s_off, s_len = pool.intern("\t".join(nexts[:6]))
        tri_map[fnv1a_64(ctx.lower().encode("ascii"))] = (s_off, s_len)
    tri_recs = sorted(tri_map.items(), key=lambda x: x[0])
    print(f"[build_xyen] English trigram triggers: {len(tri_recs)}")

    # 8. Serialize sections
    sec0 = bytes(pool.buf)

    sec1 = bytearray(len(word_recs) * 8)
    for i, (w_off, w_len, flags, q16) in enumerate(word_recs):
        struct.pack_into("<IBBH", sec1, i * 8, w_off, w_len, flags, q16)

    sec2 = bytearray(len(sc_recs) * 12)
    for i, (h, widx) in enumerate(sc_recs):
        struct.pack_into("<QI", sec2, i * 12, h, widx)

    sec3 = bytearray(len(del_recs) * 12)
    for i, (dh, widx) in enumerate(del_recs):
        struct.pack_into("<QI", sec3, i * 12, dh, widx)

    sec4 = bytearray(len(bg_recs) * 14)
    for i, (h1, idx2, q16) in enumerate(bg_recs):
        struct.pack_into("<QIH", sec4, i * 14, h1, idx2, q16)

    sec5 = bytearray(len(tri_recs) * 16)
    for i, (h, (s_off, s_len)) in enumerate(tri_recs):
        struct.pack_into("<QII", sec5, i * 16, h, s_off, s_len)

    sections = [
        (sec0, len(sec0)),
        (bytes(sec1), len(word_recs)),
        (bytes(sec2), len(sc_recs)),
        (bytes(sec3), len(del_recs)),
        (bytes(sec4), len(bg_recs)),
        (bytes(sec5), len(tri_recs)),
        (b"", 0),
        (b"", 0),
        (b"", 0),
        (b"", 0),
    ]

    header = bytearray(96)
    header[0:4] = b"XYEN"
    struct.pack_into("<I", header, 4, 1)
    cur_off = 96
    for idx_s, (blob, cnt) in enumerate(sections):
        if cur_off % 8 != 0:
            cur_off += 8 - (cur_off % 8)
        off_val = cur_off if cnt > 0 else 0
        struct.pack_into("<II", header, 16 + idx_s * 8, off_val, cnt)
        cur_off += len(blob)

    out_path.parent.mkdir(parents=True, exist_ok=True)
    with open(out_path, "wb") as f:
        f.write(header)
        written = 96
        for blob, cnt in sections:
            if cnt == 0:
                continue
            if written % 8 != 0:
                pad = 8 - (written % 8)
                f.write(b"\x00" * pad)
                written += pad
            f.write(blob)
            written += len(blob)

    print(f"[build_xyen] WROTE {out_path} ({written / 1024 / 1024:.2f} MB)")
    print(
        f"  str_pool={len(sec0)/1024/1024:.2f}MB | words={len(sec1)/1024/1024:.2f}MB | "
        f"shortcuts={len(sec2)/1024:.1f}KB | symspell={len(sec3)/1024/1024:.2f}MB | "
        f"bigrams={len(sec4)/1024/1024:.2f}MB | trigrams={len(sec5)/1024:.1f}KB"
    )


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--en-dir", required=True, help="Path to scratch/lang_src/en")
    ap.add_argument("--out", default="shared/dicts/xingyu_en.xyen")
    args = ap.parse_args()
    build_xyen(Path(args.en_dir), Path(args.out))


if __name__ == "__main__":
    main()
