package demo;

import java.nio.ByteBuffer;
import java.nio.CharBuffer;
import java.nio.Buffer;
import java.nio.charset.*;

public final class Probe {

    private static final String HEX = "0123456789ABCDEF";

    /** The chars a row spells as hex code units ("D800 0041"), so a lone surrogate is not a string literal. */
    private static char[] chars(String spec) {
        String[] parts = words(spec);
        char[] out = new char[parts.length];
        for (int i = 0; i < parts.length; i++) out[i] = (char) Integer.parseInt(parts[i], 16);
        return out;
    }

    private static String[] words(String text) {
        java.util.ArrayList<String> list = new java.util.ArrayList<>();
        StringBuilder cur = new StringBuilder();
        for (int i = 0; i < text.length(); i++) {
            char c = text.charAt(i);
            if (c == ' ') {
                if (cur.length() > 0) { list.add(cur.toString()); cur.setLength(0); }
            } else cur.append(c);
        }
        if (cur.length() > 0) list.add(cur.toString());
        return list.toArray(new String[0]);
    }

    private static String esc(String s) {
        StringBuilder sb = new StringBuilder();
        for (int i = 0; i < s.length(); i++) {
            char c = s.charAt(i);
            if (c >= 0x20 && c < 0x7f) sb.append(c);
            else {
                sb.append("\\u");
                for (int sh = 12; sh >= 0; sh -= 4) sb.append(HEX.charAt((c >> sh) & 15));
            }
        }
        return sb.toString();
    }

    private static String hex(byte[] b) {
        StringBuilder sb = new StringBuilder();
        for (int i = 0; i < b.length; i++) {
            if (i > 0) sb.append(' ');
            sb.append(HEX.charAt((b[i] >> 4) & 15)).append(HEX.charAt(b[i] & 15));
        }
        return sb.toString();
    }

    private static String hex(ByteBuffer bb) {
        byte[] b = new byte[bb.remaining()];
        bb.get(b);
        return hex(b);
    }

    private static String encEx(String csName, String input) {
        try {
            Charset cs = Charset.forName(csName);
            CharsetEncoder enc = cs.newEncoder();
            ByteBuffer bb = enc.encode(CharBuffer.wrap(input));
            return hex(bb);
        } catch (Throwable t) {
            return "EXC " + t.getClass().getName() + ": " + t.getMessage();
        }
    }

    private static String decEx(String csName, int... bytes) {
        try {
            Charset cs = Charset.forName(csName);
            CharsetDecoder dec = cs.newDecoder();
            byte[] b = new byte[bytes.length];
            for (int i = 0; i < bytes.length; i++) b[i] = (byte) bytes[i];
            CharBuffer cb = dec.decode(ByteBuffer.wrap(b));
            // return string; runner escapes non-ascii as backslash-u-XXXX.
            return cb.toString();
        } catch (Throwable t) {
            return "EXC " + t.getClass().getName() + ": " + t.getMessage();
        }
    }

    private static String canEncChar(String csName, char c) {
        try {
            CharsetEncoder enc = Charset.forName(csName).newEncoder();
            return String.valueOf(enc.canEncode(c));
        } catch (Throwable t) {
            return "EXC " + t.getClass().getName() + ": " + t.getMessage();
        }
    }

    private static String canEncStr(String csName, String s) {
        try {
            CharsetEncoder enc = Charset.forName(csName).newEncoder();
            return String.valueOf(enc.canEncode(s));
        } catch (Throwable t) {
            return "EXC " + t.getClass().getName() + ": " + t.getMessage();
        }
    }

    private static String encEx(String csName, char[] input) {
        try {
            ByteBuffer bb = Charset.forName(csName).newEncoder().encode(CharBuffer.wrap(input));
            return hex(bb);
        } catch (Throwable t) {
            return "EXC " + t.getClass().getName() + ": " + t.getMessage();
        }
    }

    private static String canEncStr(String csName, char[] input) {
        try {
            CharsetEncoder enc = Charset.forName(csName).newEncoder();
            return String.valueOf(enc.canEncode(CharBuffer.wrap(input)));
        } catch (Throwable t) {
            return "EXC " + t.getClass().getName() + ": " + t.getMessage();
        }
    }

    private static String repl(String csName) {
        try {
            byte[] r = Charset.forName(csName).newEncoder().replacement();
            return hex(r);
        } catch (Throwable t) {
            return "EXC " + t.getClass().getName() + ": " + t.getMessage();
        }
    }

    private static String decRepl(String csName) {
        try {
            return Charset.forName(csName).newDecoder().replacement();
        } catch (Throwable t) {
            return "EXC " + t.getClass().getName() + ": " + t.getMessage();
        }
    }

    private static String maxBytes(String csName) {
        try {
            return String.valueOf(Charset.forName(csName).newEncoder().maxBytesPerChar());
        } catch (Throwable t) {
            return "EXC " + t.getClass().getName() + ": " + t.getMessage();
        }
    }

    private static String avgBytes(String csName) {
        try {
            return String.valueOf(Charset.forName(csName).newEncoder().averageBytesPerChar());
        } catch (Throwable t) {
            return "EXC " + t.getClass().getName() + ": " + t.getMessage();
        }
    }

    private static String maxChars(String csName) {
        try {
            return String.valueOf(Charset.forName(csName).newDecoder().maxCharsPerByte());
        } catch (Throwable t) {
            return "EXC " + t.getClass().getName() + ": " + t.getMessage();
        }
    }

    private static String avgChars(String csName) {
        try {
            return String.valueOf(Charset.forName(csName).newDecoder().averageCharsPerByte());
        } catch (Throwable t) {
            return "EXC " + t.getClass().getName() + ": " + t.getMessage();
        }
    }

    private static String csName(String csName) {
        try {
            return Charset.forName(csName).name();
        } catch (Throwable t) {
            return "EXC " + t.getClass().getName() + ": " + t.getMessage();
        }
    }

    private static String encCharsetName(String csName) {
        try {
            return Charset.forName(csName).newEncoder().charset().name();
        } catch (Throwable t) {
            return "EXC " + t.getClass().getName() + ": " + t.getMessage();
        }
    }

    private static String decCharsetName(String csName) {
        try {
            return Charset.forName(csName).newDecoder().charset().name();
        } catch (Throwable t) {
            return "EXC " + t.getClass().getName() + ": " + t.getMessage();
        }
    }

    private static String encMalformedAction(String csName) {
        try {
            return Charset.forName(csName).newEncoder().malformedInputAction().toString();
        } catch (Throwable t) {
            return "EXC " + t.getClass().getName() + ": " + t.getMessage();
        }
    }

    private static String encUnmappableAction(String csName) {
        try {
            return Charset.forName(csName).newEncoder().unmappableCharacterAction().toString();
        } catch (Throwable t) {
            return "EXC " + t.getClass().getName() + ": " + t.getMessage();
        }
    }

    private static String decMalformedAction(String csName) {
        try {
            return Charset.forName(csName).newDecoder().malformedInputAction().toString();
        } catch (Throwable t) {
            return "EXC " + t.getClass().getName() + ": " + t.getMessage();
        }
    }

    private static String decUnmappableAction(String csName) {
        try {
            return Charset.forName(csName).newDecoder().unmappableCharacterAction().toString();
        } catch (Throwable t) {
            return "EXC " + t.getClass().getName() + ": " + t.getMessage();
        }
    }

    private static CodingErrorAction action(String name) {
        if ("REPORT".equals(name)) return CodingErrorAction.REPORT;
        if ("REPLACE".equals(name)) return CodingErrorAction.REPLACE;
        if ("IGNORE".equals(name)) return CodingErrorAction.IGNORE;
        throw new IllegalArgumentException(name);
    }

    private static String decWithAction(String csName, String malformed, String unmappable, int... bytes) {
        try {
            CharsetDecoder dec = Charset.forName(csName).newDecoder();
            dec.onMalformedInput(action(malformed));
            dec.onUnmappableCharacter(action(unmappable));
            byte[] b = new byte[bytes.length];
            for (int i = 0; i < bytes.length; i++) b[i] = (byte) bytes[i];
            CharBuffer cb = dec.decode(ByteBuffer.wrap(b));
            return cb.toString();
        } catch (Throwable t) {
            return "EXC " + t.getClass().getName() + ": " + t.getMessage();
        }
    }

    private static String encWithAction(String csName, String malformed, String unmappable, String input) {
        try {
            CharsetEncoder enc = Charset.forName(csName).newEncoder();
            enc.onMalformedInput(action(malformed));
            enc.onUnmappableCharacter(action(unmappable));
            ByteBuffer bb = enc.encode(CharBuffer.wrap(input));
            return hex(bb);
        } catch (Throwable t) {
            return "EXC " + t.getClass().getName() + ": " + t.getMessage();
        }
    }

    private static String encWithCustomRepl(String csName, String replHex, String input) {
        try {
            CharsetEncoder enc = Charset.forName(csName).newEncoder();
            // parse hex bytes like "3F" or "1A 2B"
            String[] parts = words(replHex);
            byte[] rb = new byte[parts.length];
            for (int i = 0; i < parts.length; i++) rb[i] = (byte) Integer.parseInt(parts[i], 16);
            enc.replaceWith(rb);
            enc.onMalformedInput(CodingErrorAction.REPLACE);
            enc.onUnmappableCharacter(CodingErrorAction.REPLACE);
            ByteBuffer bb = enc.encode(CharBuffer.wrap(input));
            return hex(bb);
        } catch (Throwable t) {
            return "EXC " + t.getClass().getName() + ": " + t.getMessage();
        }
    }

    private static String decWithCustomRepl(String csName, String repl, String malformed, int... bytes) {
        try {
            CharsetDecoder dec = Charset.forName(csName).newDecoder();
            dec.replaceWith(repl);
            dec.onMalformedInput(action(malformed));
            dec.onUnmappableCharacter(CodingErrorAction.REPLACE);
            byte[] b = new byte[bytes.length];
            for (int i = 0; i < bytes.length; i++) b[i] = (byte) bytes[i];
            CharBuffer cb = dec.decode(ByteBuffer.wrap(b));
            return cb.toString();
        } catch (Throwable t) {
            return "EXC " + t.getClass().getName() + ": " + t.getMessage();
        }
    }

    private static String isLegalRepl(String csName, String replHex) {
        try {
            CharsetEncoder enc = Charset.forName(csName).newEncoder();
            String[] parts = words(replHex);
            byte[] rb = new byte[parts.length];
            for (int i = 0; i < parts.length; i++) rb[i] = (byte) Integer.parseInt(parts[i], 16);
            return String.valueOf(enc.isLegalReplacement(rb));
        } catch (Throwable t) {
            return "EXC " + t.getClass().getName() + ": " + t.getMessage();
        }
    }

    private static String encWithAction(String csName, String malformed, String unmappable, char[] input) {
        try {
            CharsetEncoder enc = Charset.forName(csName).newEncoder();
            enc.onMalformedInput(action(malformed));
            enc.onUnmappableCharacter(action(unmappable));
            ByteBuffer bb = enc.encode(CharBuffer.wrap(input));
            return hex(bb);
        } catch (Throwable t) {
            return "EXC " + t.getClass().getName() + ": " + t.getMessage();
        }
    }

    private static String encWithCustomRepl(String csName, String replHex, char[] input) {
        try {
            CharsetEncoder enc = Charset.forName(csName).newEncoder();
            String[] parts = words(replHex);
            byte[] rb = new byte[parts.length];
            for (int i = 0; i < parts.length; i++) rb[i] = (byte) Integer.parseInt(parts[i], 16);
            enc.replaceWith(rb);
            enc.onMalformedInput(CodingErrorAction.REPLACE);
            enc.onUnmappableCharacter(CodingErrorAction.REPLACE);
            ByteBuffer bb = enc.encode(CharBuffer.wrap(input));
            return hex(bb);
        } catch (Throwable t) {
            return "EXC " + t.getClass().getName() + ": " + t.getMessage();
        }
    }


    private static String ex(Throwable t) {
        return "EXC " + t.getClass().getName() + ": " + t.getMessage();
    }

    /** The code units of a string, as the hex spec `chars` reads back (so a row can name a pair). */
    private static String units(String s) {
        StringBuilder sb = new StringBuilder();
        for (int i = 0; i < s.length(); i++) {
            if (i > 0) sb.append(' ');
            char c = s.charAt(i);
            for (int sh = 12; sh >= 0; sh -= 4) sb.append(HEX.charAt((c >> sh) & 15));
        }
        return sb.toString();
    }

    private static byte[] bytes(String spec) {
        String[] parts = words(spec);
        byte[] out = new byte[parts.length];
        for (int i = 0; i < parts.length; i++) out[i] = (byte) Integer.parseInt(parts[i], 16);
        return out;
    }

    private static String props(String cs) {
        try {
            Charset c = Charset.forName(cs);
            CharsetEncoder e = c.newEncoder();
            CharsetDecoder d = c.newDecoder();
            return e.charset().name() + "," + d.charset().name() + ",enc " + e.maxBytesPerChar() + " " + e.averageBytesPerChar()
                + ",dec " + d.maxCharsPerByte() + " " + d.averageCharsPerByte() + ",repl " + hex(e.replacement()) + "," + esc(d.replacement())
                + "," + e.malformedInputAction() + e.unmappableCharacterAction() + d.malformedInputAction() + d.unmappableCharacterAction()
                + "," + (c.newEncoder() == e) + (c.newDecoder() == d) + (e.charset() == c) + e.charset().equals(c);
        } catch (Throwable t) {
            return ex(t);
        }
    }

    private static String encInfo(String cs, String m, String u, char[] in) {
        CharBuffer cb = CharBuffer.wrap(in);
        try {
            CharsetEncoder e = Charset.forName(cs).newEncoder().onMalformedInput(action(m)).onUnmappableCharacter(action(u));
            ByteBuffer bb = e.encode(cb);
            String info = "pos=" + bb.position() + " lim=" + bb.limit() + " cap=" + bb.capacity() + " rem=" + bb.remaining()
                + " arr=" + bb.array().length + " has=" + bb.hasArray() + " off=" + bb.arrayOffset() + " ro=" + bb.isReadOnly()
                + " str=" + bb.toString();
            String h = hex(bb);
            return info + " bytes=" + h + " after=" + bb.position() + bb.hasRemaining() + " in=" + cb.position() + "/" + cb.remaining();
        } catch (Throwable t) {
            return ex(t) + " in=" + cb.position() + "/" + cb.remaining();
        }
    }

    private static String decInfo(String cs, String m, String u, byte[] in) {
        ByteBuffer bb = ByteBuffer.wrap(in);
        try {
            CharsetDecoder d = Charset.forName(cs).newDecoder().onMalformedInput(action(m)).onUnmappableCharacter(action(u));
            CharBuffer cb = d.decode(bb);
            String info = "pos=" + cb.position() + " lim=" + cb.limit() + " cap=" + cb.capacity() + " rem=" + cb.remaining()
                + " len=" + cb.length() + " arr=" + cb.array().length + " has=" + cb.hasArray() + " ro=" + cb.isReadOnly();
            return info + " text=" + esc(cb.toString()) + " in=" + bb.position() + "/" + bb.remaining();
        } catch (Throwable t) {
            return ex(t) + " in=" + bb.position() + "/" + bb.remaining();
        }
    }

    private static String states(String cs) {
        StringBuilder sb = new StringBuilder();
        try {
            CharsetEncoder e = Charset.forName(cs).newEncoder();
            sb.append("fresh=").append(e.canEncode("x")).append(';');
            e.encode(CharBuffer.wrap("A"));
            sb.append("afterOk=").append(e.canEncode("x")).append(';');
            try { e.encode(CharBuffer.wrap(chars("D800"))); } catch (Throwable t) { sb.append("bad=").append(t.getClass().getName()).append(';'); }
            try { sb.append(e.canEncode("x")); } catch (Throwable t) { sb.append(ex(t)); }
            sb.append(';');
            sb.append("char=").append(e.canEncode('x')).append(';');
            try { sb.append(e.canEncode("")); } catch (Throwable t) { sb.append(ex(t)); }
            sb.append(';');
            e.reset();
            sb.append("reset=").append(e.canEncode("x")).append(e.canEncode(CharBuffer.wrap(chars("D800")))).append(';');
            e.encode(CharBuffer.wrap("A"));
            sb.append("again=").append(e.canEncode("y"));
            try { e.encode(CharBuffer.wrap(chars("D800"))); } catch (Throwable t) { sb.append(";bad2"); }
            e.encode(CharBuffer.wrap("A"));
            sb.append(";recover=").append(e.canEncode("z"));
        } catch (Throwable t) {
            sb.append(ex(t));
        }
        return sb.toString();
    }

    private static String replaceChecks(String cs) {
        StringBuilder sb = new StringBuilder();
        byte[][] cases = {null, {}, {0x41}, {0x00, 0x41}, {0x41, 0x42, 0x43}, {0x41, 0x42, 0x43, 0x44}, {0x41, 0x42, 0x43, 0x44, 0x45},
            {(byte) 0x80}, {(byte) 0xFF, (byte) 0xFD}, {(byte) 0xC3, (byte) 0xA9}, {(byte) 0xE2, (byte) 0x82, (byte) 0xAC}, {(byte) 0xD8, 0x00}};
        for (byte[] c : cases) {
            try {
                CharsetEncoder e = Charset.forName(cs).newEncoder();
                CharsetEncoder r = e.replaceWith(c);
                sb.append(r == e ? "ok" : "other").append(hex(e.replacement())).append(';');
            } catch (Throwable t) {
                sb.append(t.getClass().getSimpleName()).append(':').append(t.getMessage()).append(';');
            }
        }
        return sb.toString();
    }

    private static String decoderBuilders(String cs) {
        StringBuilder sb = new StringBuilder();
        String[] cases = {null, "", "?", "ab", "é", "€", "😀"};
        for (String c : cases) {
            try {
                CharsetDecoder d = Charset.forName(cs).newDecoder();
                CharsetDecoder r = d.replaceWith(c);
                sb.append(r == d ? "ok" : "other").append(esc(d.replacement())).append(';');
            } catch (Throwable t) {
                sb.append(t.getClass().getSimpleName()).append(':').append(t.getMessage()).append(';');
            }
        }
        try { Charset.forName(cs).newDecoder().onMalformedInput(null); } catch (Throwable t) { sb.append("m:").append(t.getMessage()).append(';'); }
        try { Charset.forName(cs).newDecoder().onUnmappableCharacter(null); } catch (Throwable t) { sb.append("u:").append(t.getMessage()).append(';'); }
        try { Charset.forName(cs).newEncoder().onMalformedInput(null); } catch (Throwable t) { sb.append("em:").append(t.getMessage()).append(';'); }
        try { Charset.forName(cs).newEncoder().onUnmappableCharacter(null); } catch (Throwable t) { sb.append("eu:").append(t.getMessage()).append(';'); }
        return sb.toString();
    }

    private static String replacementCopies() {
        StringBuilder sb = new StringBuilder();
        CharsetEncoder e = StandardCharsets.UTF_8.newEncoder();
        byte[] first = e.replacement();
        byte[] second = e.replacement();
        sb.append(first == second).append(',');
        first[0] = 0x21;
        sb.append(hex(e.replacement())).append(',');
        byte[] mine = {0x41};
        e.replaceWith(mine);
        mine[0] = 0x42;
        sb.append(hex(e.replacement())).append(',');
        CharsetDecoder d = StandardCharsets.UTF_8.newDecoder();
        sb.append(d.replacement().equals(d.replacement()));
        return sb.toString();
    }

    private static String buildersReturnThis() {
        CharsetEncoder e = StandardCharsets.UTF_8.newEncoder();
        CharsetDecoder d = StandardCharsets.UTF_8.newDecoder();
        return "" + (e.onMalformedInput(CodingErrorAction.REPLACE) == e) + (e.onUnmappableCharacter(CodingErrorAction.IGNORE) == e)
            + (e.replaceWith(new byte[] {0x3F}) == e) + (e.reset() == e) + (d.onMalformedInput(CodingErrorAction.REPLACE) == d)
            + (d.onUnmappableCharacter(CodingErrorAction.IGNORE) == d) + (d.replaceWith("?") == d) + (d.reset() == d)
            + "," + e.malformedInputAction() + e.unmappableCharacterAction() + d.malformedInputAction() + d.unmappableCharacterAction();
    }

    private static String canEncodeTexts(String cs) {
        StringBuilder sb = new StringBuilder();
        String[] texts = {"", "hello", "héllo", "ÿ", "Ā", "中文", "😀", "ok €"};
        try {
            CharsetEncoder e = Charset.forName(cs).newEncoder();
            for (String t : texts) {
                sb.append(e.canEncode(t)).append(e.canEncode(CharBuffer.wrap(t))).append(e.canEncode(new StringBuilder(t).toString())).append(';');
            }
            sb.append(e.canEncode(CharBuffer.wrap(chars("D83D")))).append(e.canEncode(CharBuffer.wrap(chars("DE00 D83D")))).append(';');
            for (char c : new char[] {0, 'a', 0x7F, 0x80, 0xE9, 0xFF, 0x100, 0x20AC, 0xD7FF, 0xD800, 0xDBFF, 0xDC00, 0xDFFF, 0xE000, 0xFFFF}) {
                sb.append(e.canEncode(c) ? 'T' : 'F');
            }
        } catch (Throwable t) {
            sb.append(ex(t));
        }
        return sb.toString();
    }

    private static String canEncodeNull() {
        CharsetEncoder e = StandardCharsets.UTF_8.newEncoder();
        String a;
        try { a = String.valueOf(e.canEncode((CharSequence) null)); } catch (Throwable t) { a = ex(t); }
        try { e.encode(CharBuffer.wrap(chars("D800"))); } catch (Throwable t) { }
        String b;
        try { b = String.valueOf(e.canEncode((CharSequence) null)); } catch (Throwable t) { b = ex(t); }
        return a + " | " + b;
    }

    private static String canEncodeKeepsActions() {
        CharsetEncoder e = StandardCharsets.US_ASCII.newEncoder().onMalformedInput(CodingErrorAction.REPLACE).onUnmappableCharacter(CodingErrorAction.IGNORE);
        return "" + e.canEncode("é") + e.canEncode("a") + e.canEncode(CharBuffer.wrap(chars("D800"))) + " " + e.malformedInputAction() + e.unmappableCharacterAction();
    }

    private static String encodeNull() {
        CharsetEncoder e = StandardCharsets.UTF_8.newEncoder();
        try { return String.valueOf(e.encode((CharBuffer) null)); } catch (Throwable t) { return ex(t); }
    }

    private static String decodeNull() {
        CharsetDecoder d = StandardCharsets.UTF_8.newDecoder();
        try { return String.valueOf(d.decode((ByteBuffer) null)); } catch (Throwable t) { return ex(t); }
    }

    private static String emptyKeepsState() throws Exception {
        CharsetEncoder e = StandardCharsets.UTF_8.newEncoder();
        StringBuilder sb = new StringBuilder();
        try { e.encode(CharBuffer.wrap(chars("D800"))); } catch (Throwable t) { sb.append("bad;"); }
        sb.append(e.encode(CharBuffer.wrap("")).capacity()).append(';');
        try { sb.append(e.canEncode("x")); } catch (Throwable t) { sb.append(ex(t)); }
        CharsetDecoder d = StandardCharsets.UTF_8.newDecoder();
        sb.append(';').append(d.decode(ByteBuffer.wrap(new byte[0])).capacity());
        return sb.toString();
    }

    private static String byteBuffers() {
        StringBuilder sb = new StringBuilder();
        try { ByteBuffer.allocate(-1); } catch (Throwable t) { sb.append(ex(t)).append(';'); }
        try { ByteBuffer.wrap((byte[]) null); } catch (Throwable t) { sb.append(ex(t)).append(';'); }
        ByteBuffer a = ByteBuffer.allocate(3);
        sb.append(a.toString()).append(a.remaining()).append(a.hasRemaining()).append(a.array().length).append(a.hasArray()).append(a.isDirect()).append(';');
        ByteBuffer z = ByteBuffer.allocate(0);
        sb.append(z.hasRemaining()).append(z.capacity()).append(';');
        ByteBuffer w = ByteBuffer.wrap(new byte[] {1, 2, 3});
        sb.append(w.position()).append(w.limit()).append(w.capacity()).append(w.arrayOffset()).append(w.isReadOnly()).append(';');
        return sb.toString();
    }

    private static String charBufferOfString() {
        StringBuilder sb = new StringBuilder();
        CharBuffer c = CharBuffer.wrap("hello");
        sb.append(c.remaining()).append(c.length()).append(c.capacity()).append(c.position()).append(c.limit()).append(c.hasArray()).append(c.isReadOnly()).append(c.hasRemaining()).append(c.isDirect()).append(c.toString()).append(';');
        try { c.array(); } catch (Throwable t) { sb.append(ex(t)).append(';'); }
        try { CharBuffer.wrap((CharSequence) null); } catch (Throwable t) { sb.append(ex(t)).append(';'); }
        CharBuffer e = CharBuffer.wrap("");
        sb.append(e.hasRemaining()).append(e.capacity()).append('[').append(e.toString()).append(']');
        return sb.toString();
    }

    private static String charBufferOfArray() {
        StringBuilder sb = new StringBuilder();
        char[] data = {'a', 'b', 'c'};
        CharBuffer c = CharBuffer.wrap(data);
        sb.append(c.remaining()).append(c.length()).append(c.hasArray()).append(c.isReadOnly()).append(c.toString()).append(c.array() == data).append(';');
        data[1] = 'X';
        sb.append(c.toString()).append(';');
        try { CharBuffer.wrap((char[]) null); } catch (Throwable t) { sb.append(ex(t)).append(';'); }
        return sb.toString();
    }

    private static String aliasDecode() {
        byte[] data = {0x41, 0x42};
        ByteBuffer bb = ByteBuffer.wrap(data);
        data[1] = 0x43;
        try { return esc(StandardCharsets.UTF_8.newDecoder().decode(bb).toString()) + bb.remaining(); } catch (Throwable t) { return ex(t); }
    }

    private static String aliasGet() {
        byte[] data = {1, 2, 3, 4};
        ByteBuffer bb = ByteBuffer.wrap(data);
        data[0] = 9;
        byte[] out = new byte[2];
        ByteBuffer r = bb.get(out);
        byte[] rest = new byte[2];
        bb.get(rest);
        return (r == bb) + " " + hex(out) + " " + hex(rest) + " " + bb.position() + bb.remaining() + bb.hasRemaining() + (bb.array() == data);
    }

    private static String getUnderflow() {
        ByteBuffer bb = ByteBuffer.wrap(new byte[] {1, 2, 3});
        StringBuilder sb = new StringBuilder();
        try { bb.get(new byte[4]); } catch (Throwable t) { sb.append(ex(t)).append(';'); }
        sb.append(bb.position()).append(';');
        try { bb.get((byte[]) null); } catch (Throwable t) { sb.append(ex(t)).append(';'); }
        sb.append(bb.get(new byte[3]).remaining()).append(';');
        try { bb.get(new byte[1]); } catch (Throwable t) { sb.append(ex(t)); }
        sb.append(bb.get(new byte[0]).position());
        return sb.toString();
    }

    private static String consumes() throws Exception {
        StringBuilder sb = new StringBuilder();
        CharBuffer in = CharBuffer.wrap("abc");
        StandardCharsets.UTF_8.newEncoder().encode(in);
        sb.append(in.position()).append(in.remaining()).append(in.hasRemaining()).append('[').append(in.toString()).append("];");
        StandardCharsets.UTF_8.newEncoder().encode(in);
        sb.append(in.position()).append(';');
        ByteBuffer bb = ByteBuffer.wrap(new byte[] {0x61, 0x62});
        CharBuffer out = StandardCharsets.UTF_8.newDecoder().decode(bb);
        sb.append(bb.position()).append(bb.remaining()).append(out.toString());
        sb.append(';').append(StandardCharsets.UTF_8.newDecoder().decode(bb).capacity());
        return sb.toString();
    }

    private static String legalReplacements(String cs) {
        StringBuilder sb = new StringBuilder();
        byte[][] cases = {{}, {0x41}, {0x7F}, {(byte) 0x80}, {(byte) 0xFF}, {0x00, 0x41}, {0x41, 0x42}, {(byte) 0xC3, (byte) 0xA9}, {(byte) 0xC0, (byte) 0x80},
            {(byte) 0xE2, (byte) 0x82, (byte) 0xAC}, {(byte) 0xED, (byte) 0xA0, (byte) 0x80}, {(byte) 0xFE, (byte) 0xFF}, {(byte) 0xFF, (byte) 0xFE},
            {(byte) 0xD8, 0x00}, {(byte) 0xD8, 0x3D, (byte) 0xDE, 0x00}, {(byte) 0xDC, 0x00, (byte) 0xD8, 0x00}, {0x41, 0x42, 0x43, 0x44}};
        CharsetEncoder e = Charset.forName(cs).newEncoder();
        for (byte[] c : cases) sb.append(e.isLegalReplacement(c) ? 'T' : 'F');
        return sb.toString();
    }

    private static String types() {
        Object e = StandardCharsets.UTF_8.newEncoder();
        Object d = StandardCharsets.UTF_8.newDecoder();
        Object b = ByteBuffer.allocate(1);
        Object c = CharBuffer.wrap("x");
        return "" + (e instanceof CharsetEncoder) + (e instanceof Object) + (d instanceof CharsetDecoder) + (b instanceof ByteBuffer) + (b instanceof Buffer)
            + (c instanceof CharBuffer) + (c instanceof CharSequence) + (c instanceof Buffer) + (e instanceof String) + ((CharsetEncoder) e != null) + ((CharsetDecoder) d != null);
    }

    /** The way Just Enough Items' config serializer checks a value it wrote. */
    private static String jeiShape() {
        CharsetEncoder encoder = StandardCharsets.UTF_8.newEncoder();
        String[] values = {"true", "enableCheatModeForOp", "a é b", "中文", "😀 x", "", "line\nbreak"};
        StringBuilder sb = new StringBuilder();
        for (String v : values) sb.append(encoder.canEncode(v) ? '1' : '0');
        return sb.toString();
    }

    /** A reader over `decoder`: the first char, the rest of the text, or the exception. */
    private static String readerOver(CharsetDecoder decoder) {
        try {
            java.nio.file.Path path = java.nio.file.Paths.get("charset-probe-reader.txt");
            java.nio.file.Files.write(path, "A\u00E9\u20AC".getBytes(StandardCharsets.UTF_8));
            java.io.InputStreamReader reader = new java.io.InputStreamReader(new java.io.FileInputStream(path.toFile()), decoder);
            StringBuilder sb = new StringBuilder();
            for (int i = 0; i < 16; i++) {
                int c = reader.read();
                if (c < 0) break;
                sb.append((char) c);
            }
            reader.close();
            java.nio.file.Files.delete(path);
            return sb.toString();
        } catch (Throwable t) {
            return "EXC " + t.getClass().getName() + ": " + t.getMessage();
        }
    }

    private static String readerAfterDecodeAndReset() {
        CharsetDecoder decoder = StandardCharsets.UTF_8.newDecoder();
        try {
            decoder.decode(ByteBuffer.wrap(new byte[] {65}));
            decoder.reset();
        } catch (Throwable t) {
            return "EXC " + t.getClass().getName() + ": " + t.getMessage();
        }
        return readerOver(decoder);
    }

    /** `new InputStreamReader(null, decoder)`: the exception, whatever the decoder. */
    private static String nullReader(CharsetDecoder decoder) {
        try {
            new java.io.InputStreamReader((java.io.InputStream) null, decoder);
            return "built";
        } catch (Throwable t) {
            return "EXC " + t.getClass().getName() + ": " + t.getMessage();
        }
    }

    /** `new OutputStreamWriter(null, encoder)`: the exception, whatever the encoder. */
    private static String nullWriter(CharsetEncoder encoder) {
        try {
            new java.io.OutputStreamWriter((java.io.OutputStream) null, encoder);
            return "built";
        } catch (Throwable t) {
            return "EXC " + t.getClass().getName() + ": " + t.getMessage();
        }
    }

    /** The first unit a decoder reader reads from U+1F600 then "A": the high surrogate. */
    private static String firstUnitOfSupplementary() {
        try {
            java.nio.file.Path path = java.nio.file.Paths.get("charset-probe-supplementary.bin");
            java.nio.file.Files.write(path, new byte[] {(byte) 0xF0, (byte) 0x9F, (byte) 0x98, (byte) 0x80, 65});
            java.io.InputStreamReader reader = new java.io.InputStreamReader(new java.io.FileInputStream(path.toFile()), StandardCharsets.UTF_8.newDecoder());
            int first = reader.read();
            reader.close();
            java.nio.file.Files.delete(path);
            return Integer.toHexString(first);
        } catch (Throwable t) {
            return "EXC " + t.getClass().getName() + ": " + t.getMessage();
        }
    }

    /**
     * A reader over a new decoder on a file of UTF-8 bytes: the first unit it reads, however the
     * file was written. `drain` reads the stream to its end first.
     */
    private static String readerOverFile(int how, boolean drain) {
        try {
            java.nio.file.Path path = java.nio.file.Paths.get("charset-probe-file.txt");
            if (how == 0) {
                java.nio.file.Files.writeString(path, "\u00E9");
            } else if (how == 1) {
                try (java.io.Writer writer = new java.io.OutputStreamWriter(java.nio.file.Files.newOutputStream(path), StandardCharsets.UTF_8)) {
                    writer.write("\u00E9");
                }
            } else {
                java.nio.file.Files.writeString(path, "\uFFFD");
            }
            java.io.InputStream in = new java.io.FileInputStream(path.toFile());
            if (drain) in.readAllBytes();
            java.io.InputStreamReader reader = new java.io.InputStreamReader(in, StandardCharsets.UTF_8.newDecoder());
            int first = reader.read();
            reader.close();
            java.nio.file.Files.delete(path);
            return Integer.toString(first);
        } catch (Throwable t) {
            return "EXC " + t.getClass().getName() + ": " + t.getMessage();
        }
    }

    /** A writer over a Charset, onto a file: the bytes the file holds, or the exception. */
    private static String writerOver(Charset charset, String text) {
        try {
            java.nio.file.Path path = java.nio.file.Paths.get("charset-probe-writer.bin");
            try (java.io.Writer writer = new java.io.OutputStreamWriter(java.nio.file.Files.newOutputStream(path), charset)) {
                writer.write(text);
            }
            String bytes = hex(java.nio.file.Files.readAllBytes(path));
            java.nio.file.Files.delete(path);
            return bytes;
        } catch (Throwable t) {
            return "EXC " + t.getClass().getName() + ": " + t.getMessage();
        }
    }

    private static String charsetsOfCoders() {
        return "" + (StandardCharsets.UTF_8.newEncoder().charset() == StandardCharsets.UTF_8) + (StandardCharsets.UTF_16LE.newDecoder().charset() == StandardCharsets.UTF_16LE)
            + (Charset.forName("latin1").newEncoder().charset() == StandardCharsets.ISO_8859_1) + Charset.forName("utf8").newEncoder().charset().name();
    }

    private static String r7(int i) throws Exception {
        switch (i) {
            case 0: return "x.props.UTF-8=" + props("UTF-8");
            case 1: return "x.props.US-ASCII=" + props("US-ASCII");
            case 2: return "x.props.ISO-8859-1=" + props("ISO-8859-1");
            case 3: return "x.props.UTF-16=" + props("UTF-16");
            case 4: return "x.props.UTF-16BE=" + props("UTF-16BE");
            case 5: return "x.props.UTF-16LE=" + props("UTF-16LE");
            case 6: return "x.enc.shape.UTF-8.empty=" + encInfo("UTF-8", "REPORT", "REPORT", chars(units("")));
            case 7: return "x.enc.shape.UTF-8.A=" + encInfo("UTF-8", "REPORT", "REPORT", chars(units("A")));
            case 8: return "x.enc.shape.UTF-8.e9=" + encInfo("UTF-8", "REPORT", "REPORT", chars(units("\u00E9")));
            case 9: return "x.enc.shape.UTF-8.euro=" + encInfo("UTF-8", "REPORT", "REPORT", chars(units("\u20AC")));
            case 10: return "x.enc.shape.UTF-8.emoji=" + encInfo("UTF-8", "REPORT", "REPORT", chars(units("\uD83D\uDE00")));
            case 11: return "x.enc.shape.UTF-8.AB_e9=" + encInfo("UTF-8", "REPORT", "REPORT", chars(units("AB\u00E9")));
            case 12: return "x.enc.shape.US-ASCII.empty=" + encInfo("US-ASCII", "REPORT", "REPORT", chars(units("")));
            case 13: return "x.enc.shape.US-ASCII.A=" + encInfo("US-ASCII", "REPORT", "REPORT", chars(units("A")));
            case 14: return "x.enc.shape.US-ASCII.e9=" + encInfo("US-ASCII", "REPORT", "REPORT", chars(units("\u00E9")));
            case 15: return "x.enc.shape.US-ASCII.euro=" + encInfo("US-ASCII", "REPORT", "REPORT", chars(units("\u20AC")));
            case 16: return "x.enc.shape.US-ASCII.emoji=" + encInfo("US-ASCII", "REPORT", "REPORT", chars(units("\uD83D\uDE00")));
            case 17: return "x.enc.shape.US-ASCII.AB_e9=" + encInfo("US-ASCII", "REPORT", "REPORT", chars(units("AB\u00E9")));
            case 18: return "x.enc.shape.ISO-8859-1.empty=" + encInfo("ISO-8859-1", "REPORT", "REPORT", chars(units("")));
            case 19: return "x.enc.shape.ISO-8859-1.A=" + encInfo("ISO-8859-1", "REPORT", "REPORT", chars(units("A")));
            case 20: return "x.enc.shape.ISO-8859-1.e9=" + encInfo("ISO-8859-1", "REPORT", "REPORT", chars(units("\u00E9")));
            case 21: return "x.enc.shape.ISO-8859-1.euro=" + encInfo("ISO-8859-1", "REPORT", "REPORT", chars(units("\u20AC")));
            case 22: return "x.enc.shape.ISO-8859-1.emoji=" + encInfo("ISO-8859-1", "REPORT", "REPORT", chars(units("\uD83D\uDE00")));
            case 23: return "x.enc.shape.ISO-8859-1.AB_e9=" + encInfo("ISO-8859-1", "REPORT", "REPORT", chars(units("AB\u00E9")));
            case 24: return "x.enc.shape.UTF-16.empty=" + encInfo("UTF-16", "REPORT", "REPORT", chars(units("")));
            case 25: return "x.enc.shape.UTF-16.A=" + encInfo("UTF-16", "REPORT", "REPORT", chars(units("A")));
            case 26: return "x.enc.shape.UTF-16.e9=" + encInfo("UTF-16", "REPORT", "REPORT", chars(units("\u00E9")));
            case 27: return "x.enc.shape.UTF-16.euro=" + encInfo("UTF-16", "REPORT", "REPORT", chars(units("\u20AC")));
            case 28: return "x.enc.shape.UTF-16.emoji=" + encInfo("UTF-16", "REPORT", "REPORT", chars(units("\uD83D\uDE00")));
            case 29: return "x.enc.shape.UTF-16.AB_e9=" + encInfo("UTF-16", "REPORT", "REPORT", chars(units("AB\u00E9")));
            case 30: return "x.enc.shape.UTF-16BE.empty=" + encInfo("UTF-16BE", "REPORT", "REPORT", chars(units("")));
            case 31: return "x.enc.shape.UTF-16BE.A=" + encInfo("UTF-16BE", "REPORT", "REPORT", chars(units("A")));
            case 32: return "x.enc.shape.UTF-16BE.e9=" + encInfo("UTF-16BE", "REPORT", "REPORT", chars(units("\u00E9")));
            case 33: return "x.enc.shape.UTF-16BE.euro=" + encInfo("UTF-16BE", "REPORT", "REPORT", chars(units("\u20AC")));
            case 34: return "x.enc.shape.UTF-16BE.emoji=" + encInfo("UTF-16BE", "REPORT", "REPORT", chars(units("\uD83D\uDE00")));
            case 35: return "x.enc.shape.UTF-16BE.AB_e9=" + encInfo("UTF-16BE", "REPORT", "REPORT", chars(units("AB\u00E9")));
            case 36: return "x.enc.shape.UTF-16LE.empty=" + encInfo("UTF-16LE", "REPORT", "REPORT", chars(units("")));
            case 37: return "x.enc.shape.UTF-16LE.A=" + encInfo("UTF-16LE", "REPORT", "REPORT", chars(units("A")));
            case 38: return "x.enc.shape.UTF-16LE.e9=" + encInfo("UTF-16LE", "REPORT", "REPORT", chars(units("\u00E9")));
            case 39: return "x.enc.shape.UTF-16LE.euro=" + encInfo("UTF-16LE", "REPORT", "REPORT", chars(units("\u20AC")));
            case 40: return "x.enc.shape.UTF-16LE.emoji=" + encInfo("UTF-16LE", "REPORT", "REPORT", chars(units("\uD83D\uDE00")));
            case 41: return "x.enc.shape.UTF-16LE.AB_e9=" + encInfo("UTF-16LE", "REPORT", "REPORT", chars(units("AB\u00E9")));
            case 42: return "x.enc.fail.UTF-8=" + encInfo("UTF-8", "REPORT", "REPORT", chars("0061 0062 D800 0063 0064"));
            case 43: return "x.enc.fail.US-ASCII=" + encInfo("US-ASCII", "REPORT", "REPORT", chars("0061 0062 00E9 0063 0064"));
            case 44: return "x.enc.fail.ISO-8859-1=" + encInfo("ISO-8859-1", "REPORT", "REPORT", chars("0061 0062 20AC 0063 0064"));
            case 45: return "x.enc.fail.UTF-16=" + encInfo("UTF-16", "REPORT", "REPORT", chars("0061 0062 DC00 0063 0064"));
            case 46: return "x.enc.fail.UTF-16BE=" + encInfo("UTF-16BE", "REPORT", "REPORT", chars("0061 0062 D800 0041 0063 0064"));
            case 47: return "x.enc.fail.UTF-16LE=" + encInfo("UTF-16LE", "REPORT", "REPORT", chars("0061 0062 DC00 D800 0063 0064"));
            case 48: return "x.enc.replace.UTF-8=" + encInfo("UTF-8", "REPLACE", "REPLACE", chars("0061 D800 0062"));
            case 49: return "x.enc.ignore.UTF-8=" + encInfo("UTF-8", "IGNORE", "IGNORE", chars("0061 D800 0062"));
            default: return "NOROW";
        }
    }

    private static String r8(int i) throws Exception {
        switch (i) {
            case 0: return "x.enc.replace.US-ASCII=" + encInfo("US-ASCII", "REPLACE", "REPLACE", chars("0061 00E9 0062"));
            case 1: return "x.enc.ignore.US-ASCII=" + encInfo("US-ASCII", "IGNORE", "IGNORE", chars("0061 00E9 0062"));
            case 2: return "x.enc.replace.ISO-8859-1=" + encInfo("ISO-8859-1", "REPLACE", "REPLACE", chars("0061 20AC 0062"));
            case 3: return "x.enc.ignore.ISO-8859-1=" + encInfo("ISO-8859-1", "IGNORE", "IGNORE", chars("0061 20AC 0062"));
            case 4: return "x.enc.replace.UTF-16=" + encInfo("UTF-16", "REPLACE", "REPLACE", chars("0061 DC00 0062"));
            case 5: return "x.enc.ignore.UTF-16=" + encInfo("UTF-16", "IGNORE", "IGNORE", chars("0061 DC00 0062"));
            case 6: return "x.dec.shape.UTF-8.empty=" + decInfo("UTF-8", "REPORT", "REPORT", bytes(""));
            case 7: return "x.dec.shape.UTF-8.A=" + decInfo("UTF-8", "REPORT", "REPORT", bytes("41"));
            case 8: return "x.dec.shape.UTF-8.ABC=" + decInfo("UTF-8", "REPORT", "REPORT", bytes("41 42 43"));
            case 9: return "x.dec.shape.UTF-8.C3A9=" + decInfo("UTF-8", "REPORT", "REPORT", bytes("C3 A9"));
            case 10: return "x.dec.shape.UTF-8.FEFF0041=" + decInfo("UTF-8", "REPORT", "REPORT", bytes("FE FF 00 41"));
            case 11: return "x.dec.shape.UTF-8.FFFE4100=" + decInfo("UTF-8", "REPORT", "REPORT", bytes("FF FE 41 00"));
            case 12: return "x.dec.shape.UTF-8.80=" + decInfo("UTF-8", "REPORT", "REPORT", bytes("80"));
            case 13: return "x.dec.shape.UTF-8.F09F9880=" + decInfo("UTF-8", "REPORT", "REPORT", bytes("F0 9F 98 80"));
            case 14: return "x.dec.shape.UTF-8.E282=" + decInfo("UTF-8", "REPORT", "REPORT", bytes("E2 82"));
            case 15: return "x.dec.shape.UTF-8.D83DDE00=" + decInfo("UTF-8", "REPORT", "REPORT", bytes("D8 3D DE 00"));
            case 16: return "x.dec.shape.US-ASCII.empty=" + decInfo("US-ASCII", "REPORT", "REPORT", bytes(""));
            case 17: return "x.dec.shape.US-ASCII.A=" + decInfo("US-ASCII", "REPORT", "REPORT", bytes("41"));
            case 18: return "x.dec.shape.US-ASCII.ABC=" + decInfo("US-ASCII", "REPORT", "REPORT", bytes("41 42 43"));
            case 19: return "x.dec.shape.US-ASCII.C3A9=" + decInfo("US-ASCII", "REPORT", "REPORT", bytes("C3 A9"));
            case 20: return "x.dec.shape.US-ASCII.FEFF0041=" + decInfo("US-ASCII", "REPORT", "REPORT", bytes("FE FF 00 41"));
            case 21: return "x.dec.shape.US-ASCII.FFFE4100=" + decInfo("US-ASCII", "REPORT", "REPORT", bytes("FF FE 41 00"));
            case 22: return "x.dec.shape.US-ASCII.80=" + decInfo("US-ASCII", "REPORT", "REPORT", bytes("80"));
            case 23: return "x.dec.shape.US-ASCII.F09F9880=" + decInfo("US-ASCII", "REPORT", "REPORT", bytes("F0 9F 98 80"));
            case 24: return "x.dec.shape.US-ASCII.E282=" + decInfo("US-ASCII", "REPORT", "REPORT", bytes("E2 82"));
            case 25: return "x.dec.shape.US-ASCII.D83DDE00=" + decInfo("US-ASCII", "REPORT", "REPORT", bytes("D8 3D DE 00"));
            case 26: return "x.dec.shape.ISO-8859-1.empty=" + decInfo("ISO-8859-1", "REPORT", "REPORT", bytes(""));
            case 27: return "x.dec.shape.ISO-8859-1.A=" + decInfo("ISO-8859-1", "REPORT", "REPORT", bytes("41"));
            case 28: return "x.dec.shape.ISO-8859-1.ABC=" + decInfo("ISO-8859-1", "REPORT", "REPORT", bytes("41 42 43"));
            case 29: return "x.dec.shape.ISO-8859-1.C3A9=" + decInfo("ISO-8859-1", "REPORT", "REPORT", bytes("C3 A9"));
            case 30: return "x.dec.shape.ISO-8859-1.FEFF0041=" + decInfo("ISO-8859-1", "REPORT", "REPORT", bytes("FE FF 00 41"));
            case 31: return "x.dec.shape.ISO-8859-1.FFFE4100=" + decInfo("ISO-8859-1", "REPORT", "REPORT", bytes("FF FE 41 00"));
            case 32: return "x.dec.shape.ISO-8859-1.80=" + decInfo("ISO-8859-1", "REPORT", "REPORT", bytes("80"));
            case 33: return "x.dec.shape.ISO-8859-1.F09F9880=" + decInfo("ISO-8859-1", "REPORT", "REPORT", bytes("F0 9F 98 80"));
            case 34: return "x.dec.shape.ISO-8859-1.E282=" + decInfo("ISO-8859-1", "REPORT", "REPORT", bytes("E2 82"));
            case 35: return "x.dec.shape.ISO-8859-1.D83DDE00=" + decInfo("ISO-8859-1", "REPORT", "REPORT", bytes("D8 3D DE 00"));
            case 36: return "x.dec.shape.UTF-16.empty=" + decInfo("UTF-16", "REPORT", "REPORT", bytes(""));
            case 37: return "x.dec.shape.UTF-16.A=" + decInfo("UTF-16", "REPORT", "REPORT", bytes("41"));
            case 38: return "x.dec.shape.UTF-16.ABC=" + decInfo("UTF-16", "REPORT", "REPORT", bytes("41 42 43"));
            case 39: return "x.dec.shape.UTF-16.C3A9=" + decInfo("UTF-16", "REPORT", "REPORT", bytes("C3 A9"));
            case 40: return "x.dec.shape.UTF-16.FEFF0041=" + decInfo("UTF-16", "REPORT", "REPORT", bytes("FE FF 00 41"));
            case 41: return "x.dec.shape.UTF-16.FFFE4100=" + decInfo("UTF-16", "REPORT", "REPORT", bytes("FF FE 41 00"));
            case 42: return "x.dec.shape.UTF-16.80=" + decInfo("UTF-16", "REPORT", "REPORT", bytes("80"));
            case 43: return "x.dec.shape.UTF-16.F09F9880=" + decInfo("UTF-16", "REPORT", "REPORT", bytes("F0 9F 98 80"));
            case 44: return "x.dec.shape.UTF-16.E282=" + decInfo("UTF-16", "REPORT", "REPORT", bytes("E2 82"));
            case 45: return "x.dec.shape.UTF-16.D83DDE00=" + decInfo("UTF-16", "REPORT", "REPORT", bytes("D8 3D DE 00"));
            case 46: return "x.dec.shape.UTF-16BE.empty=" + decInfo("UTF-16BE", "REPORT", "REPORT", bytes(""));
            case 47: return "x.dec.shape.UTF-16BE.A=" + decInfo("UTF-16BE", "REPORT", "REPORT", bytes("41"));
            case 48: return "x.dec.shape.UTF-16BE.ABC=" + decInfo("UTF-16BE", "REPORT", "REPORT", bytes("41 42 43"));
            case 49: return "x.dec.shape.UTF-16BE.C3A9=" + decInfo("UTF-16BE", "REPORT", "REPORT", bytes("C3 A9"));
            default: return "NOROW";
        }
    }

    private static String r9(int i) throws Exception {
        switch (i) {
            case 0: return "x.dec.shape.UTF-16BE.FEFF0041=" + decInfo("UTF-16BE", "REPORT", "REPORT", bytes("FE FF 00 41"));
            case 1: return "x.dec.shape.UTF-16BE.FFFE4100=" + decInfo("UTF-16BE", "REPORT", "REPORT", bytes("FF FE 41 00"));
            case 2: return "x.dec.shape.UTF-16BE.80=" + decInfo("UTF-16BE", "REPORT", "REPORT", bytes("80"));
            case 3: return "x.dec.shape.UTF-16BE.F09F9880=" + decInfo("UTF-16BE", "REPORT", "REPORT", bytes("F0 9F 98 80"));
            case 4: return "x.dec.shape.UTF-16BE.E282=" + decInfo("UTF-16BE", "REPORT", "REPORT", bytes("E2 82"));
            case 5: return "x.dec.shape.UTF-16BE.D83DDE00=" + decInfo("UTF-16BE", "REPORT", "REPORT", bytes("D8 3D DE 00"));
            case 6: return "x.dec.shape.UTF-16LE.empty=" + decInfo("UTF-16LE", "REPORT", "REPORT", bytes(""));
            case 7: return "x.dec.shape.UTF-16LE.A=" + decInfo("UTF-16LE", "REPORT", "REPORT", bytes("41"));
            case 8: return "x.dec.shape.UTF-16LE.ABC=" + decInfo("UTF-16LE", "REPORT", "REPORT", bytes("41 42 43"));
            case 9: return "x.dec.shape.UTF-16LE.C3A9=" + decInfo("UTF-16LE", "REPORT", "REPORT", bytes("C3 A9"));
            case 10: return "x.dec.shape.UTF-16LE.FEFF0041=" + decInfo("UTF-16LE", "REPORT", "REPORT", bytes("FE FF 00 41"));
            case 11: return "x.dec.shape.UTF-16LE.FFFE4100=" + decInfo("UTF-16LE", "REPORT", "REPORT", bytes("FF FE 41 00"));
            case 12: return "x.dec.shape.UTF-16LE.80=" + decInfo("UTF-16LE", "REPORT", "REPORT", bytes("80"));
            case 13: return "x.dec.shape.UTF-16LE.F09F9880=" + decInfo("UTF-16LE", "REPORT", "REPORT", bytes("F0 9F 98 80"));
            case 14: return "x.dec.shape.UTF-16LE.E282=" + decInfo("UTF-16LE", "REPORT", "REPORT", bytes("E2 82"));
            case 15: return "x.dec.shape.UTF-16LE.D83DDE00=" + decInfo("UTF-16LE", "REPORT", "REPORT", bytes("D8 3D DE 00"));
            case 16: return "x.dec.fail.UTF-8=" + decInfo("UTF-8", "REPORT", "REPORT", bytes("61 62 80 63"));
            case 17: return "x.dec.replace.UTF-8=" + decInfo("UTF-8", "REPLACE", "REPORT", bytes("61 62 80 63"));
            case 18: return "x.dec.ignore.UTF-8=" + decInfo("UTF-8", "IGNORE", "REPORT", bytes("61 62 80 63"));
            case 19: return "x.dec.fail.US-ASCII=" + decInfo("US-ASCII", "REPORT", "REPORT", bytes("61 E9 62"));
            case 20: return "x.dec.replace.US-ASCII=" + decInfo("US-ASCII", "REPLACE", "REPORT", bytes("61 E9 62"));
            case 21: return "x.dec.ignore.US-ASCII=" + decInfo("US-ASCII", "IGNORE", "REPORT", bytes("61 E9 62"));
            case 22: return "x.dec.fail.UTF-16=" + decInfo("UTF-16", "REPORT", "REPORT", bytes("00 61 D8 00 00 62"));
            case 23: return "x.dec.replace.UTF-16=" + decInfo("UTF-16", "REPLACE", "REPORT", bytes("00 61 D8 00 00 62"));
            case 24: return "x.dec.ignore.UTF-16=" + decInfo("UTF-16", "IGNORE", "REPORT", bytes("00 61 D8 00 00 62"));
            case 25: return "x.dec.fail.UTF-16LE=" + decInfo("UTF-16LE", "REPORT", "REPORT", bytes("61 00 00 DC 62 00"));
            case 26: return "x.dec.replace.UTF-16LE=" + decInfo("UTF-16LE", "REPLACE", "REPORT", bytes("61 00 00 DC 62 00"));
            case 27: return "x.dec.ignore.UTF-16LE=" + decInfo("UTF-16LE", "IGNORE", "REPORT", bytes("61 00 00 DC 62 00"));
            case 28: return "x.state.UTF-8=" + states("UTF-8");
            case 29: return "x.state.US-ASCII=" + states("US-ASCII");
            case 30: return "x.state.ISO-8859-1=" + states("ISO-8859-1");
            case 31: return "x.state.UTF-16=" + states("UTF-16");
            case 32: return "x.state.UTF-16BE=" + states("UTF-16BE");
            case 33: return "x.state.UTF-16LE=" + states("UTF-16LE");
            case 34: return "x.replaceWith.UTF-8=" + replaceChecks("UTF-8");
            case 35: return "x.replaceWith.US-ASCII=" + replaceChecks("US-ASCII");
            case 36: return "x.replaceWith.ISO-8859-1=" + replaceChecks("ISO-8859-1");
            case 37: return "x.replaceWith.UTF-16=" + replaceChecks("UTF-16");
            case 38: return "x.replaceWith.UTF-16BE=" + replaceChecks("UTF-16BE");
            case 39: return "x.replaceWith.UTF-16LE=" + replaceChecks("UTF-16LE");
            case 40: return "x.decoder.builders.UTF-8=" + decoderBuilders("UTF-8");
            case 41: return "x.decoder.builders.US-ASCII=" + decoderBuilders("US-ASCII");
            case 42: return "x.decoder.builders.ISO-8859-1=" + decoderBuilders("ISO-8859-1");
            case 43: return "x.decoder.builders.UTF-16=" + decoderBuilders("UTF-16");
            case 44: return "x.decoder.builders.UTF-16BE=" + decoderBuilders("UTF-16BE");
            case 45: return "x.decoder.builders.UTF-16LE=" + decoderBuilders("UTF-16LE");
            case 46: return "x.replacement.copies=" + replacementCopies();
            case 47: return "x.builders.return.this=" + buildersReturnThis();
            case 48: return "x.canEncode.str.UTF-8=" + canEncodeTexts("UTF-8");
            case 49: return "x.canEncode.str.US-ASCII=" + canEncodeTexts("US-ASCII");
            default: return "NOROW";
        }
    }

    private static String r10(int i) throws Exception {
        switch (i) {
            case 0: return "x.canEncode.str.ISO-8859-1=" + canEncodeTexts("ISO-8859-1");
            case 1: return "x.canEncode.str.UTF-16=" + canEncodeTexts("UTF-16");
            case 2: return "x.canEncode.str.UTF-16BE=" + canEncodeTexts("UTF-16BE");
            case 3: return "x.canEncode.str.UTF-16LE=" + canEncodeTexts("UTF-16LE");
            case 4: return "x.canEncode.null=" + canEncodeNull();
            case 5: return "x.canEncode.keeps.actions=" + canEncodeKeepsActions();
            case 6: return "x.encode.null=" + encodeNull();
            case 7: return "x.decode.null=" + decodeNull();
            case 8: return "x.encode.empty.keeps.state=" + emptyKeepsState();
            case 9: return "x.buffers.byte=" + byteBuffers();
            case 10: return "x.buffers.char.string=" + charBufferOfString();
            case 11: return "x.buffers.char.array=" + charBufferOfArray();
            case 12: return "x.buffers.alias.decode=" + aliasDecode();
            case 13: return "x.buffers.alias.get=" + aliasGet();
            case 14: return "x.buffers.get.underflow=" + getUnderflow();
            case 15: return "x.buffers.encode.consumes.string=" + consumes();
            case 16: return "x.legal.UTF-8=" + legalReplacements("UTF-8");
            case 17: return "x.legal.US-ASCII=" + legalReplacements("US-ASCII");
            case 18: return "x.legal.ISO-8859-1=" + legalReplacements("ISO-8859-1");
            case 19: return "x.legal.UTF-16=" + legalReplacements("UTF-16");
            case 20: return "x.legal.UTF-16BE=" + legalReplacements("UTF-16BE");
            case 21: return "x.legal.UTF-16LE=" + legalReplacements("UTF-16LE");
            case 22: return "x.types=" + types();
            case 23: return "x.jei.shape=" + jeiShape();
            case 24: return "x.charset.of.coders=" + charsetsOfCoders();
            case 25: return "x.reader.fresh.decoder=" + readerOver(StandardCharsets.UTF_8.newDecoder());
            case 26: return "x.reader.decoder.builders=" + readerOver(StandardCharsets.UTF_8.newDecoder().onMalformedInput(CodingErrorAction.REPLACE).onUnmappableCharacter(CodingErrorAction.IGNORE).replaceWith("?"));
            case 27: return "x.reader.decoder.reset.after.decode=" + readerAfterDecodeAndReset();
            case 28: return "x.writer.charset.UTF-8=" + writerOver(StandardCharsets.UTF_8, "A\u00E9");
            case 29: return "x.writer.charset.UTF-16=" + writerOver(StandardCharsets.UTF_16, "A");
            case 30: return "x.writer.charset.UTF-16LE=" + writerOver(StandardCharsets.UTF_16LE, "A");
            case 31: return "x.writer.charset.ISO-8859-1=" + writerOver(StandardCharsets.ISO_8859_1, "\u00E9");
            case 32: return "x.reader.null.stream.utf8.decoder=" + nullReader(StandardCharsets.UTF_8.newDecoder());
            case 33: return "x.reader.null.stream.utf16.decoder=" + nullReader(StandardCharsets.UTF_16.newDecoder());
            case 34: return "x.writer.null.stream.utf8.encoder=" + nullWriter(StandardCharsets.UTF_8.newEncoder());
            case 35: return "x.writer.null.stream.ascii.encoder=" + nullWriter(StandardCharsets.US_ASCII.newEncoder());
            case 36: return "x.reader.supplementary.first.unit=" + firstUnitOfSupplementary();
            case 37: return "x.reader.file.writeString=" + readerOverFile(0, false);
            case 38: return "x.reader.file.outputStreamWriter=" + readerOverFile(1, false);
            case 39: return "x.reader.file.replacement.char=" + readerOverFile(2, false);
            case 40: return "x.reader.file.drained=" + readerOverFile(0, true);
            default: return "NOROW";
        }
    }

    // The constructors' argument checks, the plain decoder reader over a file, and the calls
    // that read a `CharBuffer` as a buffer.
    private static String r11(int i) throws Exception {
        java.io.InputStream in = new java.io.ByteArrayInputStream(new byte[] {65});
        java.io.OutputStream out = new java.io.ByteArrayOutputStream();
        java.io.InputStream noIn = null;
        java.io.OutputStream noOut = null;
        switch (i) {
            case 0: return "x.ctor.reader.null.decoder=" + made(() -> new java.io.InputStreamReader(in, (CharsetDecoder) null));
            case 1: return "x.ctor.reader.null.charset=" + made(() -> new java.io.InputStreamReader(in, (Charset) null));
            case 2: return "x.ctor.reader.null.charsetName=" + made(() -> new java.io.InputStreamReader(in, (String) null));
            case 3: return "x.ctor.writer.null.encoder=" + made(() -> new java.io.OutputStreamWriter(out, (CharsetEncoder) null));
            case 4: return "x.ctor.writer.null.charset=" + made(() -> new java.io.OutputStreamWriter(out, (Charset) null));
            case 5: return "x.ctor.writer.null.charsetName=" + made(() -> new java.io.OutputStreamWriter(out, (String) null));
            case 6: return "x.ctor.reader.null.stream.and.decoder=" + made(() -> new java.io.InputStreamReader(noIn, (CharsetDecoder) null));
            case 7: return "x.ctor.writer.null.stream.and.encoder=" + made(() -> new java.io.OutputStreamWriter(noOut, (CharsetEncoder) null));
            case 8: return "x.ctor.writer.null.stream.charset=" + made(() -> new java.io.OutputStreamWriter(noOut, StandardCharsets.UTF_8));
            case 9: return "x.ctor.writer.null.stream.charsetName=" + made(() -> new java.io.OutputStreamWriter(noOut, "UTF-8"));
            case 10: return "x.ctor.writer.null.stream=" + made(() -> new java.io.OutputStreamWriter(noOut));
            case 11: return "x.ctor.writer.null.encoder.reference=" + made(() -> {
                java.util.function.BiFunction<java.io.OutputStream, CharsetEncoder, Object> make = java.io.OutputStreamWriter::new;
                return make.apply(out, null);
            });
            case 12: return "x.ctor.reader.null.decoder.reference=" + made(() -> {
                java.util.function.BiFunction<java.io.InputStream, CharsetDecoder, Object> make = java.io.InputStreamReader::new;
                return make.apply(in, null);
            });
            case 13: return "x.ctor.writer.null.encoder.subclass=" + made(() -> new java.io.OutputStreamWriter(out, (CharsetEncoder) null) {});
            case 14: return "x.ctor.reader.null.decoder.subclass=" + made(() -> new java.io.InputStreamReader(in, (CharsetDecoder) null) {});
            case 15: return "x.reader.file.helper=" + readerInAHelper();
            case 16: return "x.reader.file.twice=" + readersOverFile(false);
            case 17: return "x.reader.file.twice.after.writes=" + readersOverFile(true);
            case 18: return "x.reader.file.lines.nio=" + linesOverFile();
            case 19: return "x.buffers.equals.string=" + "ab".equals(CharBuffer.wrap("ab"));
            case 20: return "x.buffers.listed=" + listedBuffer();
            case 21: return "x.buffers.jar.method=" + canEncodeOf(StandardCharsets.US_ASCII.newEncoder(), CharBuffer.wrap("ab"));
            case 22: return "x.reader.file.passed.to.jar.code=" + passedToJarCode();
            default: return "NOROW";
        }
    }

    private static String made(java.util.concurrent.Callable<Object> call) {
        try {
            call.call();
            return "built";
        } catch (Throwable t) {
            return ex(t);
        }
    }

    private static String readerInAHelper() throws Exception {
        java.nio.file.Path path = java.nio.file.Paths.get("charset-probe-helper.txt");
        java.nio.file.Files.writeString(path, "ABC");
        try (java.io.InputStream in = new java.io.FileInputStream(path.toFile())) {
            java.util.Objects.requireNonNull(in);
            return slurp(in);
        }
    }

    private static String slurp(java.io.InputStream in) throws java.io.IOException {
        java.io.Reader reader = new java.io.InputStreamReader(in, StandardCharsets.UTF_8.newDecoder());
        StringBuilder text = new StringBuilder();
        for (int c = reader.read(); c >= 0; c = reader.read()) text.append((char) c);
        reader.close();
        return text.toString();
    }

    private static String readersOverFile(boolean write) throws Exception {
        java.nio.file.Path path = java.nio.file.Paths.get("charset-probe-twice.txt");
        java.nio.file.Files.writeString(path, "ABC");
        String text = "";
        for (int i = 0; i < 2; i++) {
            if (write) java.nio.file.Files.writeString(java.nio.file.Paths.get("charset-probe-other.txt"), "x");
            try (java.io.InputStream in = java.nio.file.Files.newInputStream(path)) {
                text += slurp(in);
            }
        }
        return text;
    }

    private static String linesOverFile() throws Exception {
        java.nio.file.Path path = java.nio.file.Paths.get("charset-probe-lines.txt");
        java.nio.file.Files.writeString(path, "a\nb");
        try (java.io.BufferedReader reader = new java.io.BufferedReader(new java.io.InputStreamReader(
                java.nio.file.Files.newInputStream(path), StandardCharsets.UTF_8.newDecoder()))) {
            return reader.readLine() + "," + reader.readLine() + "," + reader.readLine();
        }
    }

    // The stream and its reader go through the jar's own method, lambda and interface.
    private static String passedToJarCode() throws Exception {
        java.nio.file.Path path = java.nio.file.Paths.get("charset-probe-passed.txt");
        java.nio.file.Files.writeString(path, "ABC");
        try (java.io.InputStream in = new java.io.FileInputStream(path.toFile());
                java.io.Reader reader = new java.io.InputStreamReader(in, StandardCharsets.UTF_8.newDecoder())) {
            java.util.function.Function<java.io.Reader, java.io.Reader> same = r -> r;
            return (char) readOne(in, same.apply(reader)) + "" + (char) java.util.Objects.requireNonNull(reader).read();
        }
    }

    private static int readOne(java.io.InputStream in, java.io.Reader reader) throws java.io.IOException {
        return reader.read();
    }

    private static int listedBuffer() {
        java.util.List<CharBuffer> buffers = new java.util.ArrayList<>();
        buffers.add(CharBuffer.wrap("ab"));
        return java.util.Objects.requireNonNull(buffers.get(0)).remaining();
    }

    private static boolean canEncodeOf(CharsetEncoder encoder, CharSequence text) {
        return encoder.canEncode(text);
    }

    /** Every row, one per line, as Java 25 prints it (java25.txt). */
    public static String rows() {
        StringBuilder sb = new StringBuilder();
        for (int i = 0; i < 564; i++) sb.append(line(i)).append('\n');
        return sb.toString();
    }

    /** One row, as it is printed. */
    public static String line(int i) {
        return esc(row(i));
    }

    public static String row(int i) {
        try {
            return rowOf(i);
        } catch (Throwable t) {
            return ex(t);
        }
    }

    private static String rowOf(int i) throws Exception {
        if (i < 0) return "NOROW";
        if (i < 50) return r0(i);
        if (i < 100) return r1(i - 50);
        if (i < 150) return r2(i - 100);
        if (i < 200) return r3(i - 150);
        if (i < 250) return r4(i - 200);
        if (i < 300) return r5(i - 250);
        if (i < 350) return r6(i - 300);
        if (i < 400) return r7(i - 350);
        if (i < 450) return r8(i - 400);
        if (i < 500) return r9(i - 450);
        if (i < 541) return r10(i - 500);
        if (i < 564) return r11(i - 541);
        return "NOROW";
    }
    private static String r0(int i) {
        switch (i) {
            case 0: return "utf8.name=" + csName("UTF-8");
            case 1: return "ascii.name=" + csName("US-ASCII");
            case 2: return "iso88591.name=" + csName("ISO-8859-1");
            case 3: return "utf16.name=" + csName("UTF-16");
            case 4: return "utf8.enc.charset=" + encCharsetName("UTF-8");
            case 5: return "ascii.enc.charset=" + encCharsetName("US-ASCII");
            case 6: return "iso88591.enc.charset=" + encCharsetName("ISO-8859-1");
            case 7: return "utf16.enc.charset=" + encCharsetName("UTF-16");
            case 8: return "utf8.dec.charset=" + decCharsetName("UTF-8");
            case 9: return "ascii.dec.charset=" + decCharsetName("US-ASCII");
            case 10: return "iso88591.dec.charset=" + decCharsetName("ISO-8859-1");
            case 11: return "utf16.dec.charset=" + decCharsetName("UTF-16");
            case 12: return "utf8.enc.maxBytes=" + maxBytes("UTF-8");
            case 13: return "ascii.enc.maxBytes=" + maxBytes("US-ASCII");
            case 14: return "iso88591.enc.maxBytes=" + maxBytes("ISO-8859-1");
            case 15: return "utf16.enc.maxBytes=" + maxBytes("UTF-16");
            case 16: return "utf8.enc.avgBytes=" + avgBytes("UTF-8");
            case 17: return "ascii.enc.avgBytes=" + avgBytes("US-ASCII");
            case 18: return "iso88591.enc.avgBytes=" + avgBytes("ISO-8859-1");
            case 19: return "utf16.enc.avgBytes=" + avgBytes("UTF-16");
            case 20: return "utf8.dec.maxChars=" + maxChars("UTF-8");
            case 21: return "ascii.dec.maxChars=" + maxChars("US-ASCII");
            case 22: return "iso88591.dec.maxChars=" + maxChars("ISO-8859-1");
            case 23: return "utf16.dec.maxChars=" + maxChars("UTF-16");
            case 24: return "utf8.dec.avgChars=" + avgChars("UTF-8");
            case 25: return "ascii.dec.avgChars=" + avgChars("US-ASCII");
            case 26: return "iso88591.dec.avgChars=" + avgChars("ISO-8859-1");
            case 27: return "utf16.dec.avgChars=" + avgChars("UTF-16");
            case 28: return "utf8.enc.replacement=" + repl("UTF-8");
            case 29: return "ascii.enc.replacement=" + repl("US-ASCII");
            case 30: return "iso88591.enc.replacement=" + repl("ISO-8859-1");
            case 31: return "utf16.enc.replacement=" + repl("UTF-16");
            case 32: return "utf8.dec.replacement=" + decRepl("UTF-8");
            case 33: return "ascii.dec.replacement=" + decRepl("US-ASCII");
            case 34: return "iso88591.dec.replacement=" + decRepl("ISO-8859-1");
            case 35: return "utf16.dec.replacement=" + decRepl("UTF-16");
            case 36: return "utf8.enc.malformedAction=" + encMalformedAction("UTF-8");
            case 37: return "utf8.enc.unmappableAction=" + encUnmappableAction("UTF-8");
            case 38: return "utf8.dec.malformedAction=" + decMalformedAction("UTF-8");
            case 39: return "utf8.dec.unmappableAction=" + decUnmappableAction("UTF-8");
            case 40: return "ascii.enc.malformedAction=" + encMalformedAction("US-ASCII");
            case 41: return "ascii.enc.unmappableAction=" + encUnmappableAction("US-ASCII");
            case 42: return "ascii.dec.malformedAction=" + decMalformedAction("US-ASCII");
            case 43: return "ascii.dec.unmappableAction=" + decUnmappableAction("US-ASCII");
            case 44: return "iso88591.enc.malformedAction=" + encMalformedAction("ISO-8859-1");
            case 45: return "iso88591.enc.unmappableAction=" + encUnmappableAction("ISO-8859-1");
            case 46: return "iso88591.dec.malformedAction=" + decMalformedAction("ISO-8859-1");
            case 47: return "iso88591.dec.unmappableAction=" + decUnmappableAction("ISO-8859-1");
            case 48: return "utf16.enc.malformedAction=" + encMalformedAction("UTF-16");
            case 49: return "utf16.dec.malformedAction=" + decMalformedAction("UTF-16");
            default: return "NOROW";
        }
    }
    private static String r1(int i) {
        switch (i) {
            case 0: return "utf8.canEncode.A=" + canEncChar("UTF-8", 'A');
            case 1: return "utf8.canEncode.NUL=" + canEncChar("UTF-8", '\u0000');
            case 2: return "utf8.canEncode.7F=" + canEncChar("UTF-8", '\u007F');
            case 3: return "utf8.canEncode.80=" + canEncChar("UTF-8", '\u0080');
            case 4: return "utf8.canEncode.e9=" + canEncChar("UTF-8", '\u00E9');
            case 5: return "utf8.canEncode.FF=" + canEncChar("UTF-8", '\u00FF');
            case 6: return "utf8.canEncode.euro=" + canEncChar("UTF-8", '\u20AC');
            case 7: return "utf8.canEncode.CJK=" + canEncChar("UTF-8", '\u4E2D');
            case 8: return "utf8.canEncode.highSurrogate=" + canEncChar("UTF-8", '\uD800');
            case 9: return "utf8.canEncode.lowSurrogate=" + canEncChar("UTF-8", '\uDC00');
            case 10: return "utf8.canEncode.str.A=" + canEncStr("UTF-8", "A");
            case 11: return "utf8.canEncode.str.Ae9B=" + canEncStr("UTF-8", "A\u00E9B");
            case 12: return "utf8.canEncode.str.emoji=" + canEncStr("UTF-8", "\uD83D\uDE00");
            case 13: return "utf8.canEncode.str.loneHigh=" + canEncStr("UTF-8", chars("0041 D800 0042"));
            case 14: return "utf8.canEncode.str.loneLow=" + canEncStr("UTF-8", chars("0041 DC00 0042"));

            case 15: return "ascii.canEncode.A=" + canEncChar("US-ASCII", 'A');
            case 16: return "ascii.canEncode.NUL=" + canEncChar("US-ASCII", '\u0000');
            case 17: return "ascii.canEncode.7F=" + canEncChar("US-ASCII", '\u007F');
            case 18: return "ascii.canEncode.80=" + canEncChar("US-ASCII", '\u0080');
            case 19: return "ascii.canEncode.e9=" + canEncChar("US-ASCII", '\u00E9');
            case 20: return "ascii.canEncode.FF=" + canEncChar("US-ASCII", '\u00FF');
            case 21: return "ascii.canEncode.euro=" + canEncChar("US-ASCII", '\u20AC');
            case 22: return "ascii.canEncode.CJK=" + canEncChar("US-ASCII", '\u4E2D');
            case 23: return "ascii.canEncode.highSurrogate=" + canEncChar("US-ASCII", '\uD800');
            case 24: return "ascii.canEncode.lowSurrogate=" + canEncChar("US-ASCII", '\uDC00');
            case 25: return "ascii.canEncode.str.A=" + canEncStr("US-ASCII", "A");
            case 26: return "ascii.canEncode.str.Ae9B=" + canEncStr("US-ASCII", "A\u00E9B");
            case 27: return "ascii.canEncode.str.emoji=" + canEncStr("US-ASCII", "\uD83D\uDE00");
            case 28: return "ascii.canEncode.str.loneHigh=" + canEncStr("US-ASCII", chars("0041 D800 0042"));
            case 29: return "ascii.canEncode.str.loneLow=" + canEncStr("US-ASCII", chars("0041 DC00 0042"));

            case 30: return "iso88591.canEncode.A=" + canEncChar("ISO-8859-1", 'A');
            case 31: return "iso88591.canEncode.NUL=" + canEncChar("ISO-8859-1", '\u0000');
            case 32: return "iso88591.canEncode.7F=" + canEncChar("ISO-8859-1", '\u007F');
            case 33: return "iso88591.canEncode.80=" + canEncChar("ISO-8859-1", '\u0080');
            case 34: return "iso88591.canEncode.e9=" + canEncChar("ISO-8859-1", '\u00E9');
            case 35: return "iso88591.canEncode.FF=" + canEncChar("ISO-8859-1", '\u00FF');
            case 36: return "iso88591.canEncode.100=" + canEncChar("ISO-8859-1", '\u0100');
            case 37: return "iso88591.canEncode.euro=" + canEncChar("ISO-8859-1", '\u20AC');
            case 38: return "iso88591.canEncode.highSurrogate=" + canEncChar("ISO-8859-1", '\uD800');
            case 39: return "iso88591.canEncode.lowSurrogate=" + canEncChar("ISO-8859-1", '\uDC00');
            case 40: return "iso88591.canEncode.str.A=" + canEncStr("ISO-8859-1", "A");
            case 41: return "iso88591.canEncode.str.Ae9B=" + canEncStr("ISO-8859-1", "A\u00E9B");
            case 42: return "iso88591.canEncode.str.emoji=" + canEncStr("ISO-8859-1", "\uD83D\uDE00");
            case 43: return "iso88591.canEncode.str.loneHigh=" + canEncStr("ISO-8859-1", chars("0041 D800 0042"));
            case 44: return "iso88591.canEncode.str.loneLow=" + canEncStr("ISO-8859-1", chars("0041 DC00 0042"));

            case 45: return "utf16.canEncode.A=" + canEncChar("UTF-16", 'A');
            case 46: return "utf16.canEncode.e9=" + canEncChar("UTF-16", '\u00E9');
            case 47: return "utf16.canEncode.euro=" + canEncChar("UTF-16", '\u20AC');
            case 48: return "utf16.canEncode.highSurrogate=" + canEncChar("UTF-16", '\uD800');
            case 49: return "utf16.canEncode.lowSurrogate=" + canEncChar("UTF-16", '\uDC00');
            default: return "NOROW";
        }
    }
    private static String r2(int i) {
        switch (i) {
            case 0: return "utf16.canEncode.str.A=" + canEncStr("UTF-16", "A");
            case 1: return "utf16.canEncode.str.emoji=" + canEncStr("UTF-16", "\uD83D\uDE00");
            case 2: return "utf16.canEncode.str.loneHigh=" + canEncStr("UTF-16", chars("0041 D800 0042"));
            case 3: return "utf16.canEncode.str.loneLow=" + canEncStr("UTF-16", chars("0041 DC00 0042"));
            case 4: return "utf16.canEncode.str.Ae9B=" + canEncStr("UTF-16", "A\u00E9B");

            case 5: return "utf8.encode.A=" + encEx("UTF-8", "A");
            case 6: return "utf8.encode.AB=" + encEx("UTF-8", "AB");
            case 7: return "utf8.encode.empty=" + encEx("UTF-8", "");
            case 8: return "utf8.encode.e9=" + encEx("UTF-8", "\u00E9");
            case 9: return "utf8.encode.euro=" + encEx("UTF-8", "\u20AC");
            case 10: return "utf8.encode.CJK=" + encEx("UTF-8", "\u4E2D");
            case 11: return "utf8.encode.emoji=" + encEx("UTF-8", "\uD83D\uDE00");
            case 12: return "utf8.encode.loneHigh=" + encEx("UTF-8", chars("D800"));
            case 13: return "utf8.encode.loneLow=" + encEx("UTF-8", chars("DC00"));
            case 14: return "utf8.encode.loneHighInStr=" + encEx("UTF-8", chars("0041 D800 0042"));

            case 15: return "ascii.encode.A=" + encEx("US-ASCII", "A");
            case 16: return "ascii.encode.AB=" + encEx("US-ASCII", "AB");
            case 17: return "ascii.encode.empty=" + encEx("US-ASCII", "");
            case 18: return "ascii.encode.e9=" + encEx("US-ASCII", "\u00E9");
            case 19: return "ascii.encode.7F=" + encEx("US-ASCII", "\u007F");
            case 20: return "ascii.encode.80=" + encEx("US-ASCII", "\u0080");
            case 21: return "ascii.encode.loneHigh=" + encEx("US-ASCII", chars("D800"));

            case 22: return "iso88591.encode.A=" + encEx("ISO-8859-1", "A");
            case 23: return "iso88591.encode.empty=" + encEx("ISO-8859-1", "");
            case 24: return "iso88591.encode.e9=" + encEx("ISO-8859-1", "\u00E9");
            case 25: return "iso88591.encode.FF=" + encEx("ISO-8859-1", "\u00FF");
            case 26: return "iso88591.encode.80=" + encEx("ISO-8859-1", "\u0080");
            case 27: return "iso88591.encode.100=" + encEx("ISO-8859-1", "\u0100");
            case 28: return "iso88591.encode.euro=" + encEx("ISO-8859-1", "\u20AC");
            case 29: return "iso88591.encode.loneHigh=" + encEx("ISO-8859-1", chars("D800"));

            case 30: return "utf16.encode.A=" + encEx("UTF-16", "A");
            case 31: return "utf16.encode.AB=" + encEx("UTF-16", "AB");
            case 32: return "utf16.encode.empty=" + encEx("UTF-16", "");
            case 33: return "utf16.encode.e9=" + encEx("UTF-16", "\u00E9");
            case 34: return "utf16.encode.euro=" + encEx("UTF-16", "\u20AC");
            case 35: return "utf16.encode.emoji=" + encEx("UTF-16", "\uD83D\uDE00");
            case 36: return "utf16.encode.loneHigh=" + encEx("UTF-16", chars("D800"));
            case 37: return "utf16.encode.loneLow=" + encEx("UTF-16", chars("DC00"));
            case 38: return "utf16.encode.loneHighInStr=" + encEx("UTF-16", chars("0041 D800 0042"));

            case 39: return "utf8.decode.A=" + decEx("UTF-8", 0x41);
            case 40: return "utf8.decode.AB=" + decEx("UTF-8", 0x41, 0x42);
            case 41: return "utf8.decode.empty=" + decEx("UTF-8");
            case 42: return "utf8.decode.e9=" + decEx("UTF-8", 0xC3, 0xA9);
            case 43: return "utf8.decode.euro=" + decEx("UTF-8", 0xE2, 0x82, 0xAC);
            case 44: return "utf8.decode.emoji=" + decEx("UTF-8", 0xF0, 0x9F, 0x98, 0x80);
            case 45: return "ascii.decode.A=" + decEx("US-ASCII", 0x41);
            case 46: return "ascii.decode.empty=" + decEx("US-ASCII");
            case 47: return "iso88591.decode.A=" + decEx("ISO-8859-1", 0x41);
            case 48: return "iso88591.decode.e9=" + decEx("ISO-8859-1", 0xE9);
            case 49: return "iso88591.decode.FF=" + decEx("ISO-8859-1", 0xFF);
            default: return "NOROW";
        }
    }
    private static String r3(int i) {
        switch (i) {
            case 0: return "utf8.dec.bad.80.default=" + decEx("UTF-8", 0x80);
            case 1: return "utf8.dec.bad.C3only.default=" + decEx("UTF-8", 0xC3);
            case 2: return "utf8.dec.bad.E282only.default=" + decEx("UTF-8", 0xE2, 0x82);
            case 3: return "utf8.dec.bad.F09F98only.default=" + decEx("UTF-8", 0xF0, 0x9F, 0x98);
            case 4: return "utf8.dec.bad.FF.default=" + decEx("UTF-8", 0xFF);
            case 5: return "utf8.dec.bad.C080.overlong.default=" + decEx("UTF-8", 0xC0, 0x80);
            case 6: return "utf8.dec.bad.EDA080.surrogate.default=" + decEx("UTF-8", 0xED, 0xA0, 0x80);

            case 7: return "utf8.dec.bad.80.REPORT=" + decWithAction("UTF-8", "REPORT", "REPORT", 0x80);
            case 8: return "utf8.dec.bad.80.REPLACE=" + decWithAction("UTF-8", "REPLACE", "REPLACE", 0x80);
            case 9: return "utf8.dec.bad.80.IGNORE=" + decWithAction("UTF-8", "IGNORE", "IGNORE", 0x80);
            case 10: return "utf8.dec.bad.C3only.REPORT=" + decWithAction("UTF-8", "REPORT", "REPORT", 0xC3);
            case 11: return "utf8.dec.bad.C3only.REPLACE=" + decWithAction("UTF-8", "REPLACE", "REPLACE", 0xC3);
            case 12: return "utf8.dec.bad.C3only.IGNORE=" + decWithAction("UTF-8", "IGNORE", "IGNORE", 0xC3);
            case 13: return "utf8.dec.bad.E282only.REPLACE=" + decWithAction("UTF-8", "REPLACE", "REPLACE", 0xE2, 0x82);
            case 14: return "utf8.dec.bad.E282only.IGNORE=" + decWithAction("UTF-8", "IGNORE", "IGNORE", 0xE2, 0x82);
            case 15: return "utf8.dec.bad.F09F98only.REPLACE=" + decWithAction("UTF-8", "REPLACE", "REPLACE", 0xF0, 0x9F, 0x98);
            case 16: return "utf8.dec.bad.F09F98only.IGNORE=" + decWithAction("UTF-8", "IGNORE", "IGNORE", 0xF0, 0x9F, 0x98);
            case 17: return "utf8.dec.bad.FF.REPLACE=" + decWithAction("UTF-8", "REPLACE", "REPLACE", 0xFF);
            case 18: return "utf8.dec.bad.FF.IGNORE=" + decWithAction("UTF-8", "IGNORE", "IGNORE", 0xFF);
            case 19: return "utf8.dec.bad.C080.REPLACE=" + decWithAction("UTF-8", "REPLACE", "REPLACE", 0xC0, 0x80);
            case 20: return "utf8.dec.bad.EDA080.REPLACE=" + decWithAction("UTF-8", "REPLACE", "REPLACE", 0xED, 0xA0, 0x80);
            case 21: return "utf8.dec.bad.EDA080.IGNORE=" + decWithAction("UTF-8", "IGNORE", "IGNORE", 0xED, 0xA0, 0x80);

            case 22: return "ascii.dec.bad.80.default=" + decEx("US-ASCII", 0x80);
            case 23: return "ascii.dec.bad.FF.default=" + decEx("US-ASCII", 0xFF);
            case 24: return "ascii.dec.bad.80.REPLACE=" + decWithAction("US-ASCII", "REPLACE", "REPLACE", 0x80);
            case 25: return "ascii.dec.bad.80.IGNORE=" + decWithAction("US-ASCII", "IGNORE", "IGNORE", 0x80);
            case 26: return "ascii.dec.bad.80.REPORT=" + decWithAction("US-ASCII", "REPORT", "REPORT", 0x80);

            case 27: return "iso88591.dec.bad.80.default=" + decEx("ISO-8859-1", 0x80);
            case 28: return "iso88591.dec.bad.FF.REPLACE=" + decWithAction("ISO-8859-1", "REPLACE", "REPLACE", 0xFF);
            case 29: return "iso88591.dec.bad.FF.IGNORE=" + decWithAction("ISO-8859-1", "IGNORE", "IGNORE", 0xFF);

            case 30: return "utf16.dec.bad.41only.default=" + decEx("UTF-16", 0x41);
            case 31: return "utf16.dec.bad.41only.REPLACE=" + decWithAction("UTF-16", "REPLACE", "REPLACE", 0x41);
            case 32: return "utf16.dec.bad.41only.IGNORE=" + decWithAction("UTF-16", "IGNORE", "IGNORE", 0x41);

            case 33: return "utf8.dec.validThenBad.41_80.REPLACE=" + decWithAction("UTF-8", "REPLACE", "REPLACE", 0x41, 0x80);
            case 34: return "utf8.dec.validThenBad.41_80.IGNORE=" + decWithAction("UTF-8", "IGNORE", "IGNORE", 0x41, 0x80);
            case 35: return "utf8.dec.badThenValid.80_41.REPLACE=" + decWithAction("UTF-8", "REPLACE", "REPLACE", 0x80, 0x41);
            case 36: return "utf8.dec.badThenValid.80_41.IGNORE=" + decWithAction("UTF-8", "IGNORE", "IGNORE", 0x80, 0x41);

            case 37: return "utf8.dec.bad.C3_41.truncatedThenAscii.REPLACE=" + decWithAction("UTF-8", "REPLACE", "REPLACE", 0xC3, 0x41);
            case 38: return "utf8.dec.bad.C3_41.truncatedThenAscii.IGNORE=" + decWithAction("UTF-8", "IGNORE", "IGNORE", 0xC3, 0x41);
            case 39: return "utf8.dec.bad.E2_82_41.truncated3ThenAscii.REPLACE=" + decWithAction("UTF-8", "REPLACE", "REPLACE", 0xE2, 0x82, 0x41);

            case 40: return "ascii.enc.bad.e9.REPORT=" + encWithAction("US-ASCII", "REPORT", "REPORT", "\u00E9");
            case 41: return "ascii.enc.bad.e9.REPLACE=" + encWithAction("US-ASCII", "REPLACE", "REPLACE", "\u00E9");
            case 42: return "ascii.enc.bad.e9.IGNORE=" + encWithAction("US-ASCII", "IGNORE", "IGNORE", "\u00E9");
            case 43: return "iso88591.enc.bad.100.REPORT=" + encWithAction("ISO-8859-1", "REPORT", "REPORT", "\u0100");
            case 44: return "iso88591.enc.bad.100.REPLACE=" + encWithAction("ISO-8859-1", "REPLACE", "REPLACE", "\u0100");
            case 45: return "iso88591.enc.bad.100.IGNORE=" + encWithAction("ISO-8859-1", "IGNORE", "IGNORE", "\u0100");

            case 46: return "utf8.enc.bad.loneHigh.REPORT=" + encWithAction("UTF-8", "REPORT", "REPORT", chars("D800"));
            case 47: return "utf8.enc.bad.loneHigh.REPLACE=" + encWithAction("UTF-8", "REPLACE", "REPLACE", chars("D800"));
            case 48: return "utf8.enc.bad.loneHigh.IGNORE=" + encWithAction("UTF-8", "IGNORE", "IGNORE", chars("D800"));
            case 49: return "utf8.enc.bad.loneLow.REPLACE=" + encWithAction("UTF-8", "REPLACE", "REPLACE", chars("DC00"));
            default: return "NOROW";
        }
    }
    private static String r4(int i) {
        switch (i) {
            case 0: return "utf8.enc.bad.loneLow.IGNORE=" + encWithAction("UTF-8", "IGNORE", "IGNORE", chars("DC00"));
            case 1: return "utf8.enc.bad.loneHighInStr.REPLACE=" + encWithAction("UTF-8", "REPLACE", "REPLACE", chars("0041 D800 0042"));
            case 2: return "utf8.enc.bad.loneHighInStr.IGNORE=" + encWithAction("UTF-8", "IGNORE", "IGNORE", chars("0041 D800 0042"));
            case 3: return "utf8.enc.bad.loneHighInStr.REPORT=" + encWithAction("UTF-8", "REPORT", "REPORT", chars("0041 D800 0042"));
            case 4: return "utf8.enc.bad.loneLowInStr.REPLACE=" + encWithAction("UTF-8", "REPLACE", "REPLACE", chars("0041 DC00 0042"));

            case 5: return "utf16.enc.bad.loneHigh.REPORT=" + encWithAction("UTF-16", "REPORT", "REPORT", chars("D800"));
            case 6: return "utf16.enc.bad.loneHigh.REPLACE=" + encWithAction("UTF-16", "REPLACE", "REPLACE", chars("D800"));
            case 7: return "utf16.enc.bad.loneHigh.IGNORE=" + encWithAction("UTF-16", "IGNORE", "IGNORE", chars("D800"));
            case 8: return "utf16.enc.bad.loneLow.REPLACE=" + encWithAction("UTF-16", "REPLACE", "REPLACE", chars("DC00"));
            case 9: return "utf16.enc.bad.loneHighInStr.REPLACE=" + encWithAction("UTF-16", "REPLACE", "REPLACE", chars("0041 D800 0042"));
            case 10: return "utf16.enc.bad.loneHighInStr.IGNORE=" + encWithAction("UTF-16", "IGNORE", "IGNORE", chars("0041 D800 0042"));

            case 11: return "ascii.enc.bad.loneHigh.REPLACE=" + encWithAction("US-ASCII", "REPLACE", "REPLACE", chars("D800"));
            case 12: return "ascii.enc.bad.loneHigh.IGNORE=" + encWithAction("US-ASCII", "IGNORE", "IGNORE", chars("D800"));
            case 13: return "iso88591.enc.bad.loneHigh.REPLACE=" + encWithAction("ISO-8859-1", "REPLACE", "REPLACE", chars("D800"));
            case 14: return "iso88591.enc.bad.loneHigh.IGNORE=" + encWithAction("ISO-8859-1", "IGNORE", "IGNORE", chars("D800"));

            case 15: return "utf8.dec.bad.C1BF.REPLACE=" + decWithAction("UTF-8", "REPLACE", "REPLACE", 0xC1, 0xBF);
            case 16: return "utf8.dec.bad.F5_80_80_80.REPLACE=" + decWithAction("UTF-8", "REPLACE", "REPLACE", 0xF5, 0x80, 0x80, 0x80);
            case 17: return "utf8.dec.bad.ED_BF_BF.REPLACE=" + decWithAction("UTF-8", "REPLACE", "REPLACE", 0xED, 0xBF, 0xBF);
            case 18: return "utf8.dec.bad.E0_80_80.REPLACE=" + decWithAction("UTF-8", "REPLACE", "REPLACE", 0xE0, 0x80, 0x80);
            case 19: return "utf8.dec.bad.F0_80_80_80.REPLACE=" + decWithAction("UTF-8", "REPLACE", "REPLACE", 0xF0, 0x80, 0x80, 0x80);

            case 20: return "utf16.dec.A=" + decEx("UTF-16", 0xFE, 0xFF, 0x00, 0x41);
            case 21: return "utf16.dec.empty=" + decEx("UTF-16");
            case 22: return "utf16.dec.noBOM.AB=" + decEx("UTF-16", 0x00, 0x41, 0x00, 0x42);
            case 23: return "utf16.dec.BE.BOM.A=" + decEx("UTF-16", 0xFE, 0xFF, 0x00, 0x41);
            case 24: return "utf16.dec.LE.BOM.A=" + decEx("UTF-16", 0xFF, 0xFE, 0x41, 0x00);

            case 25: return "utf8.enc.validThenBad.A_loneHigh_B.REPLACE=" + encWithAction("UTF-8", "REPLACE", "REPLACE", chars("0041 D800 0042"));
            case 26: return "ascii.enc.validThenBad.A_e9_B.REPLACE=" + encWithAction("US-ASCII", "REPLACE", "REPLACE", "A\u00E9B");
            case 27: return "iso88591.enc.validThenBad.A_100_B.REPLACE=" + encWithAction("ISO-8859-1", "REPLACE", "REPLACE", "A\u0100B");

            case 28: return "utf8.enc.bad.loneHigh.REPORT.msg=" + encWithAction("UTF-8", "REPORT", "REPORT", chars("D800"));
            case 29: return "ascii.enc.bad.e9.REPORT.msg=" + encWithAction("US-ASCII", "REPORT", "REPORT", "\u00E9");
            case 30: return "utf8.dec.bad.80.REPORT.msg=" + decWithAction("UTF-8", "REPORT", "REPORT", 0x80);

            case 31: return "utf8.encode.surrogatePair=" + encEx("UTF-8", "\uD83D\uDE00");
            case 32: return "ascii.encode.surrogatePair=" + encEx("US-ASCII", "\uD83D\uDE00");
            case 33: return "iso88591.encode.surrogatePair=" + encEx("ISO-8859-1", "\uD83D\uDE00");
            case 34: return "utf16.encode.surrogatePair=" + encEx("UTF-16", "\uD83D\uDE00");

            case 35: return "utf8.canEncode.str.empty=" + canEncStr("UTF-8", "");
            case 36: return "ascii.canEncode.str.empty=" + canEncStr("US-ASCII", "");
            case 37: return "iso88591.canEncode.str.empty=" + canEncStr("ISO-8859-1", "");
            case 38: return "utf16.canEncode.str.empty=" + canEncStr("UTF-16", "");

            case 39: return "utf8.enc.replacementBytes=" + repl("UTF-8");
            case 40: return "ascii.enc.replacementBytes=" + repl("US-ASCII");
            case 41: return "iso88591.enc.replacementBytes=" + repl("ISO-8859-1");
            case 42: return "utf16.enc.replacementBytes=" + repl("UTF-16");

            case 43: return "utf8.dec.replacementStr=" + decRepl("UTF-8");
            case 44: return "ascii.dec.replacementStr=" + decRepl("US-ASCII");
            case 45: return "iso88591.dec.replacementStr=" + decRepl("ISO-8859-1");
            case 46: return "utf16.dec.replacementStr=" + decRepl("UTF-16");

            case 47: return "utf16.enc.bad.unpairedHighAtEnd.REPLACE=" + encWithAction("UTF-16", "REPLACE", "REPLACE", chars("0041 D800"));
            case 48: return "utf8.enc.bad.unpairedHighAtEnd.REPLACE=" + encWithAction("UTF-8", "REPLACE", "REPLACE", chars("0041 D800"));
            case 49: return "ascii.enc.bad.unpairedHighAtEnd.REPLACE=" + encWithAction("US-ASCII", "REPLACE", "REPLACE", chars("0041 D800"));
            default: return "NOROW";
        }
    }

    private static String r5(int i) {
        switch (i) {
            case 0: return "utf8.isLegalRepl.3F=" + isLegalRepl("UTF-8", "3F");
            case 1: return "ascii.isLegalRepl.3F=" + isLegalRepl("US-ASCII", "3F");
            case 2: return "iso88591.isLegalRepl.3F=" + isLegalRepl("ISO-8859-1", "3F");
            case 3: return "utf16.isLegalRepl.3F00=" + isLegalRepl("UTF-16", "3F 00");
            case 4: return "utf16.isLegalRepl.FFFD=" + isLegalRepl("UTF-16", "FF FD");
            case 5: return "utf8.isLegalRepl.empty=" + isLegalRepl("UTF-8", "");
            case 6: return "ascii.isLegalRepl.80=" + isLegalRepl("US-ASCII", "80");
            case 7: return "iso88591.isLegalRepl.80=" + isLegalRepl("ISO-8859-1", "80");

            case 8: return "utf8.enc.customRepl.2A.loneHigh=" + encWithCustomRepl("UTF-8", "2A", chars("D800"));
            case 9: return "ascii.enc.customRepl.2A.e9=" + encWithCustomRepl("US-ASCII", "2A", "\u00E9");
            case 10: return "iso88591.enc.customRepl.2A.100=" + encWithCustomRepl("ISO-8859-1", "2A", "\u0100");

            case 11: return "utf8.dec.customRepl.X.80=" + decWithCustomRepl("UTF-8", "X", "REPLACE", 0x80);
            case 12: return "ascii.dec.customRepl.X.80=" + decWithCustomRepl("US-ASCII", "X", "REPLACE", 0x80);

            case 13: return "utf8.canEncode.D7FF=" + canEncChar("UTF-8", '\uD7FF');
            case 14: return "utf8.canEncode.E000=" + canEncChar("UTF-8", '\uE000');
            case 15: return "utf8.canEncode.FFFF=" + canEncChar("UTF-8", '\uFFFF');
            case 16: return "ascii.canEncode.D7FF=" + canEncChar("US-ASCII", '\uD7FF');
            case 17: return "iso88591.canEncode.D7FF=" + canEncChar("ISO-8859-1", '\uD7FF');
            case 18: return "iso88591.canEncode.E000=" + canEncChar("ISO-8859-1", '\uE000');
            case 19: return "iso88591.canEncode.FFFF=" + canEncChar("ISO-8859-1", '\uFFFF');
            case 20: return "utf16.canEncode.D7FF=" + canEncChar("UTF-16", '\uD7FF');
            case 21: return "utf16.canEncode.E000=" + canEncChar("UTF-16", '\uE000');
            case 22: return "utf16.canEncode.FFFF=" + canEncChar("UTF-16", '\uFFFF');

            case 23: return "utf8.encode.D7FF=" + encEx("UTF-8", "\uD7FF");
            case 24: return "utf8.encode.E000=" + encEx("UTF-8", "\uE000");
            case 25: return "utf8.encode.FFFF=" + encEx("UTF-8", "\uFFFF");
            case 26: return "iso88591.encode.D7FF=" + encEx("ISO-8859-1", "\uD7FF");
            case 27: return "iso88591.encode.E000=" + encEx("ISO-8859-1", "\uE000");
            case 28: return "iso88591.encode.FFFF=" + encEx("ISO-8859-1", "\uFFFF");

            case 29: return "utf16.dec.bad.D800only.REPLACE=" + decWithAction("UTF-16", "REPLACE", "REPLACE", 0xD8, 0x00);
            case 30: return "utf16.dec.bad.DC00only.REPLACE=" + decWithAction("UTF-16", "REPLACE", "REPLACE", 0xDC, 0x00);
            case 31: return "utf16.dec.bad.D800_D800.REPLACE=" + decWithAction("UTF-16", "REPLACE", "REPLACE", 0xD8, 0x00, 0xD8, 0x00);
            case 32: return "utf16.dec.bad.DC00_D800.REPLACE=" + decWithAction("UTF-16", "REPLACE", "REPLACE", 0xDC, 0x00, 0xD8, 0x00);

            case 33: return "utf8.dec.bad.F4_90_80_80.REPLACE=" + decWithAction("UTF-8", "REPLACE", "REPLACE", 0xF4, 0x90, 0x80, 0x80);
            case 34: return "utf8.dec.bad.F4_8F_BF_BF.REPLACE=" + decWithAction("UTF-8", "REPLACE", "REPLACE", 0xF4, 0x8F, 0xBF, 0xBF);
            case 35: return "utf8.dec.bad.E0_9F_BF.REPLACE=" + decWithAction("UTF-8", "REPLACE", "REPLACE", 0xE0, 0x9F, 0xBF);
            case 36: return "utf8.dec.bad.E0_A0_80.REPLACE=" + decWithAction("UTF-8", "REPLACE", "REPLACE", 0xE0, 0xA0, 0x80);
            case 37: return "utf8.dec.bad.80_80.REPLACE=" + decWithAction("UTF-8", "REPLACE", "REPLACE", 0x80, 0x80);
            case 38: return "utf8.dec.bad.80_80.IGNORE=" + decWithAction("UTF-8", "IGNORE", "IGNORE", 0x80, 0x80);

            case 39: return "utf16.enc.malformedAction=" + encMalformedAction("UTF-16");
            case 40: return "utf16.enc.unmappableAction=" + encUnmappableAction("UTF-16");
            case 41: return "utf16.dec.malformedAction=" + decMalformedAction("UTF-16");
            case 42: return "utf16.dec.unmappableAction=" + decUnmappableAction("UTF-16");

            case 43: return "ascii.dec.replacementStr.hex=" + decRepl("US-ASCII");
            case 44: return "iso88591.dec.replacementStr.hex=" + decRepl("ISO-8859-1");
            case 45: return "utf8.dec.replacementStr.hex=" + decRepl("UTF-8");
            case 46: return "utf16.dec.replacementStr.hex=" + decRepl("UTF-16");

            case 47: return "utf16.encode.BMPmax=" + encEx("UTF-16", "\uFFFF");
            case 48: return "utf16.encode.D7FF=" + encEx("UTF-16", "\uD7FF");
            case 49: return "utf16.encode.E000=" + encEx("UTF-16", "\uE000");
            default: return "NOROW";
        }
    }

    private static String r6(int i) {
        switch (i) {
            case 0: return "utf8.enc.bad.loneHighThenA.REPLACE=" + encWithAction("UTF-8", "REPLACE", "REPLACE", chars("D800 0041"));
            case 1: return "utf8.enc.bad.loneLowThenA.REPLACE=" + encWithAction("UTF-8", "REPLACE", "REPLACE", chars("DC00 0041"));
            case 2: return "utf8.enc.bad.A_loneLow_B.REPLACE=" + encWithAction("UTF-8", "REPLACE", "REPLACE", chars("0041 DC00 0042"));
            case 3: return "utf16.enc.bad.loneHighThenA.REPLACE=" + encWithAction("UTF-16", "REPLACE", "REPLACE", chars("D800 0041"));
            case 4: return "utf16.enc.bad.loneLowThenA.REPLACE=" + encWithAction("UTF-16", "REPLACE", "REPLACE", chars("DC00 0041"));

            case 5: return "ascii.enc.bad.highChar.REPLACE=" + encWithAction("US-ASCII", "REPLACE", "REPLACE", "\u0100");
            case 6: return "ascii.enc.bad.highChar.IGNORE=" + encWithAction("US-ASCII", "IGNORE", "IGNORE", "\u0100");
            case 7: return "ascii.enc.bad.highChar.REPORT=" + encWithAction("US-ASCII", "REPORT", "REPORT", "\u0100");

            case 8: return "iso88591.enc.bad.euro.REPLACE=" + encWithAction("ISO-8859-1", "REPLACE", "REPLACE", "\u20AC");
            case 9: return "iso88591.enc.bad.euro.IGNORE=" + encWithAction("ISO-8859-1", "IGNORE", "IGNORE", "\u20AC");
            case 10: return "iso88591.enc.bad.euro.REPORT=" + encWithAction("ISO-8859-1", "REPORT", "REPORT", "\u20AC");

            case 11: return "utf8.dec.bad.C2_41.REPLACE=" + decWithAction("UTF-8", "REPLACE", "REPLACE", 0xC2, 0x41);
            case 12: return "utf8.dec.bad.E1_80_41.REPLACE=" + decWithAction("UTF-8", "REPLACE", "REPLACE", 0xE1, 0x80, 0x41);
            case 13: return "utf8.dec.bad.F1_80_80_41.REPLACE=" + decWithAction("UTF-8", "REPLACE", "REPLACE", 0xF1, 0x80, 0x80, 0x41);

            case 14: return "utf16.dec.BOMonly=" + decEx("UTF-16", 0xFE, 0xFF);
            case 15: return "utf16.dec.LEBOMonly=" + decEx("UTF-16", 0xFF, 0xFE);
            case 16: return "utf16.dec.noBOM.empty=" + decEx("UTF-16");
            case 17: return "utf16.dec.bad.odd.00.REPLACE=" + decWithAction("UTF-16", "REPLACE", "REPLACE", 0x00);
            case 18: return "utf16.dec.bad.odd.00_41_00.REPLACE=" + decWithAction("UTF-16", "REPLACE", "REPLACE", 0x00, 0x41, 0x00);

            case 19: return "utf8.reset.encodeAfterBad=" + resetEncodeAfterBad("UTF-8");
            case 20: return "ascii.reset.encodeAfterBad=" + resetEncodeAfterBad("US-ASCII");
            case 21: return "iso88591.reset.encodeAfterBad=" + resetEncodeAfterBad("ISO-8859-1");
            case 22: return "utf16.reset.encodeAfterBad=" + resetEncodeAfterBad("UTF-16");

            case 23: return "utf8.canEncode.str.loneHighLow=" + canEncStr("UTF-8", chars("D800 D800"));
            case 24: return "utf16.canEncode.str.loneHighLow=" + canEncStr("UTF-16", chars("D800 D800"));
            case 25: return "ascii.canEncode.str.loneHighLow=" + canEncStr("US-ASCII", chars("D800 D800"));
            case 26: return "iso88591.canEncode.str.loneHighLow=" + canEncStr("ISO-8859-1", chars("D800 D800"));

            case 27: return "utf8.encode.loneHighLow=" + encEx("UTF-8", chars("D800 D800"));
            case 28: return "utf16.encode.loneHighLow=" + encEx("UTF-16", chars("D800 D800"));
            case 29: return "ascii.encode.loneHighLow=" + encEx("US-ASCII", chars("D800 D800"));
            case 30: return "iso88591.encode.loneHighLow=" + encEx("ISO-8859-1", chars("D800 D800"));

            case 31: return "utf8.enc.bad.revPair.REPLACE=" + encWithAction("UTF-8", "REPLACE", "REPLACE", chars("DC00 D800"));
            case 32: return "utf16.enc.bad.revPair.REPLACE=" + encWithAction("UTF-16", "REPLACE", "REPLACE", chars("DC00 D800"));

            case 33: return "utf8.decode.2byteMin=" + decEx("UTF-8", 0xC2, 0x80);
            case 34: return "utf8.decode.2byteMax=" + decEx("UTF-8", 0xDF, 0xBF);
            case 35: return "utf8.decode.3byteMin=" + decEx("UTF-8", 0xE0, 0xA0, 0x80);
            case 36: return "utf8.decode.3byteMax=" + decEx("UTF-8", 0xEF, 0xBF, 0xBF);
            case 37: return "utf8.decode.4byteMin=" + decEx("UTF-8", 0xF0, 0x90, 0x80, 0x80);
            case 38: return "utf8.decode.4byteMax=" + decEx("UTF-8", 0xF4, 0x8F, 0xBF, 0xBF);

            case 39: return "utf16.dec.surrogatePair=" + decEx("UTF-16", 0xFE, 0xFF, 0xD8, 0x3D, 0xDE, 0x00);
            case 40: return "utf16.dec.reversedSurrogates.REPLACE=" + decWithAction("UTF-16", "REPLACE", "REPLACE", 0xDE, 0x00, 0xD8, 0x3D);

            case 41: return "utf8.canEncode.str.revPair=" + canEncStr("UTF-8", chars("DC00 D800"));
            case 42: return "utf16.canEncode.str.revPair=" + canEncStr("UTF-16", chars("DC00 D800"));
            case 43: return "ascii.canEncode.str.revPair=" + canEncStr("US-ASCII", chars("DC00 D800"));
            case 44: return "iso88591.canEncode.str.revPair=" + canEncStr("ISO-8859-1", chars("DC00 D800"));

            case 45: return "utf8.encode.revPair=" + encEx("UTF-8", chars("DC00 D800"));
            case 46: return "utf16.encode.revPair=" + encEx("UTF-16", chars("DC00 D800"));

            case 47: return "ascii.encode.00=" + encEx("US-ASCII", "\u0000");
            case 48: return "iso88591.encode.00=" + encEx("ISO-8859-1", "\u0000");
            case 49: return "utf8.encode.00=" + encEx("UTF-8", "\u0000");
            default: return "NOROW";
        }
    }

    private static String resetEncodeAfterBad(String csName) {
        try {
            CharsetEncoder enc = Charset.forName(csName).newEncoder();
            enc.onMalformedInput(CodingErrorAction.REPORT);
            enc.onUnmappableCharacter(CodingErrorAction.REPORT);
            // first encode a bad char to potentially put encoder in bad state
            try {
                enc.encode(CharBuffer.wrap(chars("D800")));
            } catch (Throwable t) {
                // ignore
            }
            enc.reset();
            ByteBuffer bb = enc.encode(CharBuffer.wrap("A"));
            return hex(bb);
        } catch (Throwable t) {
            return "EXC " + t.getClass().getName() + ": " + t.getMessage();
        }
    }
}
