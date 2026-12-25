#!/usr/bin/env python3
"""Compares the coder state rule of `charset_coder.rs` with the JDK's, sequence by sequence.

    javac -d gen St.java && java -cp gen St > st.txt && python3 CheckState.py st.txt

`St` prints, for UTF-8 and UTF-16, encoder and decoder, every sequence of 4 operations and what
each one answered. The rule here is the one `charset_coder.rs` runs: a whole-buffer coding that
fails leaves the coder `END`, one that finishes leaves it `FLUSHED`, an empty input answers
before touching the state, `reset()` makes it `RESET`, and `canEncode(CharSequence)` refuses
`END` and otherwise leaves `RESET`; `canEncode(char)` never looks at the state.
"""
import ast
import re
import sys

ILLEGAL_STATE = "EXC:IllegalStateException:Current state = CODING_END, new state = CODING"
MALFORMED = "EXC:MalformedInputException:Input length = 1"


def model(kind, charset, ops):
    got, state, replace = [], "RESET", False
    utf16 = charset == "UTF-16"
    for op in ops:
        if kind == "E":
            if op == 0:
                state = "FLUSHED"
                got.append("encOk:%d" % (4 if utf16 else 1))
            elif op == 1:
                if replace:
                    state = "FLUSHED"
                    got.append("encBad:%d" % (4 if utf16 else 1))
                else:
                    state = "END"
                    got.append(MALFORMED)
            elif op in (2, 3, 8):
                if state == "END":
                    got.append(ILLEGAL_STATE)
                else:
                    state = "RESET"
                    got.append({2: "canCs:true", 3: "canCsBad:false", 8: "canCsEmpty:true"}[op])
            elif op == 4:
                state = "RESET"
                got.append("reset:true")
            elif op == 5:
                replace = True
                got.append("onMal:true")
            elif op == 6:
                got.append("canChar:true")
            elif op == 7:
                got.append("encEmpty:0")
            elif op == 9:
                # `?` alone is not a legal UTF-16 replacement.
                got.append("EXC:IllegalArgumentException:Illegal replacement" if utf16 else "replaceWith:true")
        else:
            if op == 0:
                # One byte is no UTF-16 unit: malformed there, so it follows the action.
                if utf16 and not replace:
                    state = "END"
                    got.append(MALFORMED)
                else:
                    state = "FLUSHED"
                    got.append("decOk:1")
            elif op == 1:
                if replace:
                    state = "FLUSHED"
                    got.append("decBad:1")
                else:
                    state = "END"
                    got.append(MALFORMED)
            elif op == 4:
                state = "RESET"
                got.append("reset:true")
            elif op == 5:
                replace = True
                got.append("onMal:true")
            elif op == 7:
                got.append("decEmpty:0")
            elif op == 9:
                got.append("replaceWith:true")
    return " ; ".join(got) + " ;"


def main():
    checked = bad = 0
    for line in open(sys.argv[1]):
        kind, charset, ops, result = re.match(r"([ED]) (\S+) (\[.*?\]) => (.*)$", line.rstrip("\n")).groups()
        want = model(kind, charset, ast.literal_eval(ops))
        checked += 1
        if want != result.strip():
            bad += 1
            if bad <= 10:
                print(line.strip(), "\n  model", want)
    print(f"{checked} checked, {bad} differ")
    sys.exit(1 if bad else 0)


main()
