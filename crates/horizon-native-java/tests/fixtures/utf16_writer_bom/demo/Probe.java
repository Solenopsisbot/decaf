package demo;

import java.io.BufferedInputStream;
import java.io.BufferedOutputStream;
import java.io.ByteArrayInputStream;
import java.io.InputStream;
import java.io.BufferedReader;
import java.io.FileInputStream;
import java.io.FileReader;
import java.io.IOException;
import java.io.InputStreamReader;
import java.io.Reader;
import java.io.StringReader;
import java.io.StringWriter;
import java.util.Arrays;
import java.util.Scanner;
import java.util.List;
import java.util.TreeSet;
import java.io.ByteArrayOutputStream;
import java.io.DataOutputStream;
import java.io.FilterOutputStream;
import java.io.File;
import java.io.FileOutputStream;
import java.io.FileWriter;
import java.io.OutputStream;
import java.io.OutputStreamWriter;
import java.io.PrintStream;
import java.io.PrintWriter;
import java.io.Writer;
import java.io.BufferedWriter;
import java.nio.charset.Charset;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardOpenOption;

/**
 * Bytes a writer puts into a sink, for every charset the model encodes and every route a mod
 * reaches them by. One row = one route, one charset, one text; each row is hex of the sink bytes
 * (or of the decoded chars for the toString routes), or "EXC class: message". Run in an empty
 * directory: the file routes write and delete `u1-N.bin` there.
 */
public final class Probe {
    static final String[] CHARSETS = {"UTF-8", "UTF-16", "UTF-16BE", "UTF-16LE", "US-ASCII", "ISO-8859-1"};
    static final String[] TEXTS = {"ascii", "bmp", "emoji", "empty"};
    static final String[] SHORT_TEXTS = {"bmp", "emoji"};
    static final String[] SHAPE_CHARSETS = {"UTF-8", "UTF-16", "UTF-16LE", "US-ASCII"};
    /** A lone surrogate cannot be held as text: these routes only show it stays counted. */
    static final String[] LONE_ROUTES = {
        "bos.osw.cs", "bos.ps.cs", "bos.pw.cs", "bos.osw.int", "bos.osw.chars", "file.osw.nio.cs",
        "str.getbytes.cs",
    };

    /** Routes run over every charset and every text. */
    static final String[] ROUTES = {
        "bos.osw.cs", "bos.osw.name", "bos.osw.flush", "bos.osw.unflushed", "bos.buf", "bos.pw.osw",
        "bos.pw.cs", "bos.ps.cs", "bos.ps.name", "bos.tostring.cs", "bos.tostring.name", "bos.tostring",
        "bos.size", "bos.size.unflushed", "bos.bytes.tostring", "str.getbytes.cs", "str.getbytes.name",
        "file.osw.nio.cs", "file.osw.fos.cs", "file.osw.name", "file.bw.nio", "file.writestring",
        "file.filewriter", "file.pw.file.cs", "file.pw.name", "file.ps.fos", "file.osw.flush",
        "file.osw.unflushed",
    };
    /** Routes about write shapes and lifetimes: bmp and emoji only. */
    static final String[] SHAPE_ROUTES = {
        "bos.osw.multi", "bos.osw.int", "bos.osw.chars", "bos.osw.range", "bos.osw.append",
        "bos.osw.closetwice", "bos.osw.writeafterclose", "bos.ps.println", "bos.ps.writebytes",
        "bos.osw.reuse", "bos.osw.twowriters", "bos.pw.println",
        "file.osw.multi", "file.osw.append", "file.osw.twowriters", "file.osw.truncate",
        "bos.raw.int", "bos.raw.bytes", "bos.raw.range", "bos.raw.mixed", "bos.raw.afterclose",
        "bos.osw.intbig", "bos.osw.chars.split", "bos.osw.append.chars", "bos.osw.range.bad",
        "bos.pw.kinds", "bos.ps.kinds", "bos.pw.printf", "bos.pw.buf", "bos.osw.flushafterclose",
        "bos.pw.afterclose", "bos.ps.afterclose", "bos.osw.innerflush", "bos.osw.big",
        "bos.default.osw", "bos.default.pw", "bos.default.ps", "str.getbytes.default",
        "file.ps.unflushed", "file.osw.big", "sw.close.write",
        "bos.osw.name.lower", "bos.osw.name.alias", "bos.osw.other.name",
        "bos.osw.utf32", "bos.pw.noflush", "bos.pw.checkerror", "bos.buf.flush", "sw.append",
        "sw.pw.kinds", "bos.osw.bigclose", "file.osw.bigclose",
    };

    /**
     * Routes found by review: autoFlush and checkError over a file, appends (the byte-order mark
     * is written once per writer opened), the charset of an append, streams other than the
     * modelled ones under a writer, a stream closed through the writer that wraps it, spilled
     * and held text read through File.length, and arguments that must throw. bmp and emoji only.
     */
    static final String[] REVIEW_ROUTES = {
        "file.pw.autoflush.fos", "file.pw.autoflush.fw", "file.pw.printf.autoflush",
        "file.pw.checkerror", "file.pw.noautoflush",
        "file.ws.append.twice", "file.ws.append.u8", "file.ws.append.cs.after.u8",
        "file.fw.append.default", "file.fw.cs.append.twice", "file.fw.cs.append.pre",
        "file.fw.cs.append.str", "file.bw.nio.append.twice", "file.fw.cs.append.false",
        "file.bw.bos.fos", "file.dos.osw", "file.pw.bos", "bos.filter.osw", "bos.gzip.osw",
        "bos.anon.osw", "file.bw.bos.close", "file.ps.bos",
        "bos.osw.innerwrite", "bos.osw.innerflush.after", "file.fw.innerwrite",
        "file.osw.fosclose", "file.pw.innerwrite", "bos.osw.outerafterinner", "sw.pw.innerwrite",
        "file.fw.length.big", "file.bw.length.big", "file.pw.length.big", "file.fw.length.small",
        "file.fw.lines.unflushed", "file.bw.fw.innerflush", "file.empty.lines",
        "bos.osw.nullname", "bos.osw.nullcs", "bos.ps.nullname", "bos.ps.nullcs",
        "file.pw.badname", "file.ps.badname", "bos.osw.badname", "bos.osw.nullwrite",
        "bos.bw.nullwrite", "bos.pw.nullwrite", "file.ps.string.truncate",
        "bos.osw.getencoding.closed", "bos.osw.getencoding", "file.ps.loop",
        "file.nio.pw.noflush.close", "file.nio.pw.flush.close", "file.lines.shapes", "file.bw.nio.write.create", "file.bw.nio.create.truncate",
    };
    /** Lone surrogates that reach a writer through String methods, not a literal. */
    static final String[] REVIEW_LONE_ROUTES = {
        "bos.osw.valueof.lone", "bos.osw.substring.lone", "bos.ps.printobj.lone",
        "bos.ps.printf.lone", "bos.pw.valueof.lone", "file.bw.valueof.lone",
        "bos.osw.builder.lone", "bos.osw.newstring.lone", "bos.osw.chartostring.lone",
        "bos.osw.concat.lone", "bos.osw.array.lone", "file.pw.printobj.lone",
    };

    /**
     * Routes found by the second review of the writer family, over every charset and every text:
     * `Files.write(path, lines)`, and the readers that decode a file's bytes in a charset.
     */
    static final String[] FIX_FULL_ROUTES = {
        "lines.write.cs", "lines.write.set", "lines.write.sb", "rd.isr.fis", "rd.isr.name",
        "rd.filereader", "rd.lines.cs", "rd.readalllines.cs", "rd.readstring.cs", "rd.newbr.cs",
    };
    /** Raw bytes, as a reader decodes them in every charset; the text key is `raw`. */
    static final String[] FIX_CHARSET_ROUTES = {
        "rd.raw.even", "rd.raw.odd", "rd.raw.bebom", "rd.raw.lebom", "rd.raw.pair", "rd.raw.lonehigh",
        "rd.raw.even.fr", "rd.raw.empty", "rd.raw.bomonly",
    };
    /**
     * Routes found by the second review: raw bytes and writers over one stream, two writers over
     * one stream or one file, a file deleted or moved under a writer, files that cannot be opened,
     * null and invalid arguments, `Files.write(path, lines)` shapes.
     */
    static final String[] FIX_ROUTES = {
        "lines.write.default", "lines.write.readback", "lines.write.truncate", "lines.write.emptylist",
        "lines.write.emptyline", "lines.write.append", "lines.write.null", "lines.write.array",
        "fos.bom.osw", "nio.bom.osw", "fos.byte.osw", "fos.bytes.osw", "fos.osw.then.byte",
        "nio.osw.then.byte", "fos.pw.then.byte", "fos.pw.osw.then.byte", "fos.osw.unflushed.bytes",
        "fos.two.osw.bom", "fos.two.osw.order", "fos.two.ps", "nio.two.osw", "fos.two.pw",
        "fos.ps.osw.mix", "fos.osw.single", "fos.raw.only", "fos.two.osw.closeorder",
        "del.fw.flush", "del.fw.empty", "del.pw.nio", "del.fos", "move.fw", "del.after.close",
        "del.bw.nio", "del.nio.is.open",
        "open.fw.noparent.string", "open.fw.noparent.file", "open.pw.noparent.string",
        "open.pw.noparent.file", "open.fos.noparent.file", "open.fos.noparent.string",
        "open.nio.bw.noparent", "open.nio.ws.noparent", "open.nio.wbytes.noparent",
        "open.nio.os.noparent", "open.nio.wlines.noparent", "open.fw.dir", "open.pw.dir",
        "open.fos.dir", "open.nio.bw.dir", "open.fw.mkdirs.ok",
        "null.osw", "null.osw.cs", "null.pw.os", "null.pw.writer", "null.ps", "null.ps.cs",
        "null.fw.string", "null.fw.file", "null.pw.string", "null.pw.file", "null.fos.file",
        "null.bw", "null.bw.size", "bw.size0", "bw.sizeneg", "br.size0", "br.sizeneg", "bw.size1",
        "br.size1",
        "fw.two.trunc", "fw.two.offset", "fw.two.pw", "fw.one.ok",
        "tmp.ws.ok", "tmp.fw.ok", "tmp.write.ok", "tmp.fos.ok", "tmp.deep.noparent",
        "null.osw.name", "null.pw.os.flag", "null.pw.writer.flag", "null.ps.flag", "null.ps.name",
        "null.fw.string.append", "null.fos.string", "bw.null.size0", "br.null.size0",
        "null.pw.string.cs", "open.fw.abs.dir", "open.fos.abs.dir", "open.pw.abs.dir",
        "open.fw.abs.noparent", "open.fos.abs.noparent", "open.fos.abs.noparent.file",
        "open.pw.abs.noparent", "open.fw.fileparent", "open.fw.root", "open.nio.ws.dir",
    };

    /**
     * Routes found by the third review of the writer family: paths with `.` and `..` segments, a
     * file a writer has open touched by another call, readers over streams that other readers or
     * files have used, `File.createNewFile`, `mkdir` and `mkdirs`, a reader's lines and the
     * text of a truncated sequence. Over four charsets and the `bmp` and `emoji` texts.
     */
    static final String[] R3_ROUTES = {
        "np.fw.dotdot", "np.fw.dotdot.file", "np.pw.dotdot", "np.fos.dotdot", "np.fos.dotdot.file",
        "np.nio.write.dotdot", "np.nio.wlines.dotdot", "np.nio.ws.dotdot", "np.nio.bw.dotdot",
        "np.nio.os.dotdot", "np.fw.dot", "np.fw.dotsegment", "np.fw.slashslash", "np.fw.nul",
        "np.fw.absdotdot", "np.fw.missing.then.parent", "np.fw.p.dot", "np.fw.sibling",
        "np.reader.dotdot", "np.fis.dotdot", "np.nio.readstring.dotdot", "np.nio.readbytes.dotdot",
        "np.nio.newbr.dotdot", "np.cnf.dotdot", "np.cnf.missing", "np.cnf.new", "np.cnf.again",
        "np.cnf.dir", "np.mkdir.new", "np.mkdir.again", "np.mkdirs.again", "np.mkdirs.nested",
        "np.mkdir.missingparent", "np.mkdir.dot", "np.mkdirs.dot", "np.mkdir.dotdot",
        "np.mkdir.root", "np.mkdirs.root", "np.mkdir.file", "np.mkdirs.file", "np.mkdir.dotdotdir",
        "np.cnf.dotdot.exists", "np.cnf.nul",
        "fo.fw.ws", "fo.fw.wbytes", "fo.fw.wlines", "fo.fw.readbytes", "fo.fw.readstring",
        "fo.fw.reader", "fo.fw.copy", "fo.fw.exists", "fo.fos.ws", "fo.fos.wbytes", "fo.fos.reader",
        "fo.pw.ws", "fo.bw.ws", "fo.fw.fw", "fo.fw.then.closed", "fo.fw.ws.read.after",
        "fo.fw.append.ws", "fo.nio.os.ws", "fo.fw.truncate", "fo.fw.delete", "fo.fw.move",
        "fo.fw.size", "fo.fw.length",
        "rdc.isr.bais.nope", "rdc.isr.bais.nullcs", "rdc.isr.bais.nullname", "rdc.isr.fis.nope",
        "rdc.isr.fis.nullcs", "rdc.isr.fis.nullname", "rdc.fr.nullstring", "rdc.fr.nullfile",
        "rdc.fis.nullstring", "rdc.fis.nullfile", "rdc.fr.nope", "rdc.fr.nullcs",
        "rdc.br.afterclose", "rdc.fr.afterclose", "rdc.isr.afterclose", "rdc.br.doubleclose",
        "rdc.fis.dir", "rdc.fr.dir", "rdc.readstring.dir", "rdc.readbytes.dir", "rdc.newbr.dir",
        "rdc.fis.missing", "rdc.fr.missing", "rdc.readstring.missing",
        "mix.isr.fis", "mix.isr.avail", "mix.bis", "mix.bis.avail", "mix.fr.rewrite",
        "mix.fis.rewrite", "mix.isr.only", "mix.bis.only", "mix.fr.append", "mix.br.rewrite",
        "pso.osw.file", "pso.osw.bos", "pso.pw.file", "pso.pw.bos", "pso.ps.file", "pso.osw.only",
        "u8.trunc2", "u8.trunc2.lead", "u8.trunc2.tail", "u8.trunc3", "u8.f4bad", "u8.trunc.e0",
        "u8.trunc.single", "u8.trunc.f0", "u8.ok",
        "u8.mal.readstring.a", "u8.mal.readstring.b", "u8.mal.readstring.c", "u8.mal.readalllines.a",
        "u8.mal.readalllines.b", "u8.mal.readalllines.c", "u8.mal.lines.a", "u8.mal.lines.b",
        "u8.mal.lines.c", "u8.mal.newbr.a", "u8.mal.newbr.b", "u8.mal.newbr.c", "u8.mal.fr.a",
        "u8.mal.fr.b", "u8.mal.fr.c", "u8.mal.isr.a", "u8.mal.isr.b", "u8.mal.isr.c",
        "ps.mkdir.again", "prop.fileencoding", "prop.nativeencoding", "prop.stdoutencoding",
        "sc.dotdot", "sc.dir", "sc.open", "sc.rewrite", "sc.ok", "sc.missing",
        "rdc.inner.closed", "rdc.isr.innerclose", "rdc.outer.close.inner", "fo.fw.copy.over",
        "fo.fw.copy.stream",
        "u8.t.0", "u8.t.1", "u8.t.2", "u8.t.3", "u8.t.4", "u8.t.5", "u8.t.6", "u8.t.7", "u8.t.8",
        "u8.t.9",
    };
    /** The charsets and the line shapes of the reader rows (`rl.*`). */
    static final String[] LINE_CHARSETS = {"UTF-8", "ISO-8859-1", "US-ASCII", "UTF-16", "UTF-16LE"};
    static final String[] LINE_TEXTS = {
        "crcr", "cr_end", "lfcr", "lfcr_only", "crlfcr", "lf", "crlf", "crlf_only", "empty", "cr_only",
        "lf_only", "mixed", "trailing", "double_crlf", "crcrlf", "lflf",
    };
    static final String[] LINE_ROUTES = {"rl.fr", "rl.nbr", "rl.isr", "rl.lines", "rl.readalllines"};
    /** Charset names the model does not encode, illegal names and unsupported names. */
    static final String[] CS_NAMES = {
        "UTF-32", "UTF-32BE", "windows-1252", "cp1252", "Cp1252", "UnicodeBig", "UnicodeBigUnmarked",
        "UnicodeLittle", "UnicodeLittleUnmarked", "unicode", "X-UTF-16LE-BOM", "", "a b",
        "UTF-16BE ", "nope", "default", "utf8", "latin1", "UTF-8", "-x", "x_y", "ISO-8859-15",
        "US_ASCII", "Big5", "Shift_JIS", "UTF-7",
    };
    static final String[] CS_ROUTES = {
        "cs.forname", "cs.issupported", "cs.string.name", "cs.getbytes.name", "cs.osw.name",
        "cs.isr.name", "cs.fw.name", "cs.ps.name",
    };


    /**
     * Routes of the fourth review of the writer family: a reader built over a stream that was read
     * already or that another reader holds, `Files.create*`/`copy`/`move` over files, directories
     * and paths below a file, dot segments, NUL, an empty path and a name that is too long, the
     * message of a missing file, a write to a closed `Files.newOutputStream` stream, `skip` on
     * readers, system properties, and a counted read in a loop. One charset, one text: the rows
     * run in the fixed directory `u1-r4`. A row that prints an operating system message runs under
     * an English locale (`LC_ALL=en_US.UTF-8`): the text is the C library's.
     */
    static final String[] MACHINE_KEYS = {
        "java.vendor", "java.home", "os.arch", "os.version", "user.name", "user.language",
        "java.vm.version", "java.runtime.version", "java.vm.vendor", "java.class.path",
    };
    static final String[] R4_BASE = {
        "r4.f1.fis.read1.isr", "r4.f1.fis.skip.br", "r4.f1.nio.read2.isr", "r4.f1.bis.read.isr",
        "r4.f1.fis.then.bis.isr", "r4.f1.fis.read1.br", "r4.f1.two.isr", "r4.f1.avail.isr",
        "r4.f1.fresh.isr", "r4.f1.isr.noread.isr2", "r4.f1.fresh.br", "r4.f1.nio.fresh.isr",
        "r4.cd.ef", "r4.cd.under.ef", "r4.cd.missing", "r4.cf.ef", "r4.cd.nd", "r4.cf.nd.f",
        "r4.cds.nd", "r4.cds.new", "r4.cds.under.ef", "r4.cd.new", "r4.cf.new", "r4.cf.under.ef",
        "r4.copy.ef.under", "r4.copy.ef.nd.replace", "r4.copy.ok", "r4.move.ok",
        "r4.move.replace", "r4.copy.exists", "r4.move.nd", "r4.copy.nd", "r4.move.missing",
        "r4.copy.missing", "r4.copy.to.missingparent", "r4.move.to.missingparent",
        "r4.dot.file.delete.dotdot", "r4.dot.file.delete.dot", "r4.dot.file.exists.dotdot",
        "r4.dot.file.exists.dot", "r4.dot.nio.exists", "r4.dot.nio.delete", "r4.dot.nio.deleteifexists",
        "r4.dot.nio.move", "r4.dot.nio.copy", "r4.dot.nio.isdir", "r4.dot.nio.isfile",
        "r4.nul.createfile", "r4.nul.createdir", "r4.nul.createdirs", "r4.nul.copyto", "r4.nul.moveto",
        "r4.nul.delete", "r4.nul.canonical", "r4.long.createdir", "r4.long.createfile",
        "r4.long.delete", "r4.long.copyto", "r4.empty.createdir", "r4.empty.createfile",
        "r4.empty.move", "r4.empty.copy", "r4.empty.exists", "r4.empty.file.exists",
        "r4.fnf.fis", "r4.fnf.fr", "r4.fnf.fis.file", "r4.fnf.under.fis", "r4.fnf.under.fr",
        "r4.nio.newbr.missing", "r4.nio.newis.missing", "r4.nio.readstring.under",
        "r4.nio.newbr.under", "r4.nio.ws.write.under", "r4.nio.ws.append.under",
        "r4.nio.ws.write.missing", "r4.nio.delete.under", "r4.nio.deleteifexists.under",
        "r4.file.delete.under", "r4.nio.exists.under",
        "r4.os.int", "r4.os.arr", "r4.os.range", "r4.os.zero", "r4.os.flush", "r4.os.close2",
        "r4.os.range.offset", "r4.fos.int", "r4.fos.arr", "r4.fos.range", "r4.fos.zero",
        "r4.fos.flush", "r4.fos.close2",
        "r4.skip.fr", "r4.skip.br", "r4.skip.reader", "r4.skip.isr", "r4.skip.past",
        "r4.skip.neg.br", "r4.skip.neg.fr", "r4.skip.sr", "r4.skip.then.read", "r4.skip.zero",
        "r4.prop.exact", "r4.prop.null", "r4.prop.empty", "r4.prop.null2", "r4.prop.empty2",
        "r4.prop.default",
        "r4.loop.fr.rewrite", "r4.loop.isr.bais", "r4.loop.br.rewrite",
    };
    /**
     * `skip` that ends inside a surrogate pair (the reader is left at the low surrogate) or inside
     * a UTF-8 sequence (the byte stream is left at a continuation byte), and the controls that
     * skip the whole pair or sequence; then `File.length()` while a writer holds a run of small
     * writes back (`r4.spill.*`). Appended after the other rows so their lines stay as they were.
     */
    static final String[] R4_TAIL = {
        "r4.skip.pair.split.fr", "r4.skip.pair.split.br", "r4.skip.pair.split.sr",
        "r4.skip.pair.split.readline", "r4.skip.pair.whole.fr", "r4.skip.pair.whole.sr",
        "r4.skip.utf8.split.fis", "r4.skip.utf8.whole.fis",
        "r4.spill.small.utf8", "r4.spill.small.utf16", "r4.spill.under.utf8",
        "r4.skip.utf8.split.bais", "r4.skip.utf8.whole.bais",
    };
    static final String[] R4_ROUTES = r4Routes();
    static final String[] R4_CHARSETS = {"UTF-8"};

    static String[] r4Routes() {
        List<String> all = new java.util.ArrayList<>(Arrays.asList(R4_BASE));
        for (String key : MACHINE_KEYS) {
            all.add("r4.prop.m." + key);
        }
        all.addAll(Arrays.asList(R4_TAIL));
        return all.toArray(new String[0]);
    }

    /**
     * The maintainer's second review of the writer family: UTF-8 readers over files whose bytes are
     * not the UTF-8 of the text written (`r5.u8.*`), a decoder's error actions (`r5.dec.*`), writers
     * that hold text back and interleaved writes (`r5.wr.*`), a print stream's byte-order mark
     * (`r5.ps.*`), calls on closed writers and streams (`r5.cl.*`), the path in a missing file's
     * message (`r5.path.*`), `Files.writeString` of a builder (`r5.ws.*`) and negative sizes
     * (`r5.neg.*`). Appended after the other rows so their lines stay as they were.
     */
    static final String[] R5_ROUTES = {
        "r5.u8.be.rs", "r5.u8.be.ral", "r5.u8.be.lines", "r5.u8.be.nbr", "r5.u8.be.fr", "r5.u8.be.fru",
        "r5.u8.be.isr", "r5.u8.be.isn", "r5.u8.be.br", "r5.u8.le.rs", "r5.u8.le.ral", "r5.u8.le.lines",
        "r5.u8.le.nbr", "r5.u8.le.fr", "r5.u8.le.fru", "r5.u8.le.isr", "r5.u8.le.isn", "r5.u8.le.br", "r5.u8.bom.rs",
        "r5.u8.bom.ral", "r5.u8.bom.lines", "r5.u8.bom.nbr", "r5.u8.bom.fr", "r5.u8.bom.fru", "r5.u8.bom.isr",
        "r5.u8.bom.isn", "r5.u8.bom.br", "r5.u8.latin.rs", "r5.u8.latin.ral", "r5.u8.latin.lines", "r5.u8.latin.nbr",
        "r5.u8.latin.fr", "r5.u8.latin.fru", "r5.u8.latin.isr", "r5.u8.latin.isn", "r5.u8.latin.br", "r5.u8.mix.rs",
        "r5.u8.mix.ral", "r5.u8.mix.lines", "r5.u8.mix.nbr", "r5.u8.mix.fr", "r5.u8.mix.fru", "r5.u8.mix.isr",
        "r5.u8.mix.isn", "r5.u8.mix.br", "r5.u8.surr.rs", "r5.u8.surr.ral", "r5.u8.surr.lines", "r5.u8.surr.nbr",
        "r5.u8.surr.fr", "r5.u8.surr.fru", "r5.u8.surr.isr", "r5.u8.surr.isn", "r5.u8.surr.br", "r5.u8.list.rs",
        "r5.u8.list.ral", "r5.u8.list.lines", "r5.u8.list.nbr", "r5.u8.list.fr", "r5.u8.list.fru", "r5.u8.list.isr",
        "r5.u8.list.isn", "r5.u8.list.br", "r5.u8.fos.rs", "r5.u8.fos.ral", "r5.u8.fos.lines", "r5.u8.fos.nbr",
        "r5.u8.fos.fr", "r5.u8.fos.fru", "r5.u8.fos.isr", "r5.u8.fos.isn", "r5.u8.fos.br", "r5.u8.ok.rs",
        "r5.u8.ok.ral", "r5.u8.ok.lines", "r5.u8.ok.nbr", "r5.u8.ok.fr", "r5.u8.ok.fru", "r5.u8.ok.isr",
        "r5.u8.ok.isn", "r5.u8.ok.br", "r5.u8.mv.fr", "r5.u8.cp.rs", "r5.u8.mv.rs", "r5.dec.report.ff",
        "r5.dec.report.ascii", "r5.dec.report.e9", "r5.dec.report.bom", "r5.dec.report.utf16be", "r5.dec.report.res",
        "r5.dec.ignore.ff", "r5.dec.ignore.ascii", "r5.dec.ignore.e9", "r5.dec.ignore.bom", "r5.dec.ignore.utf16be",
        "r5.dec.ignore.res", "r5.dec.replace.ff", "r5.dec.replace.ascii", "r5.dec.replace.e9", "r5.dec.replace.bom",
        "r5.dec.replace.utf16be", "r5.dec.replace.res", "r5.dec.replaceq.ff", "r5.dec.replaceq.ascii",
        "r5.dec.replaceq.e9", "r5.dec.replaceq.bom", "r5.dec.replaceq.utf16be", "r5.dec.replaceq.res",
        "r5.wr.sw.pw", "r5.wr.sw.pw.lines", "r5.wr.sw.pw.object", "r5.wr.sw.pw.stack", "r5.wr.sw.pw.buffer",
        "r5.wr.sw.pw.valueof", "r5.wr.sw.pw.concat", "r5.wr.sw.bw.unflushed", "r5.wr.sw.bw.buffer",
        "r5.wr.sw.bw.valueof", "r5.wr.sw.bw.flushed", "r5.wr.sw.bw.closed", "r5.wr.sw.bw.empty",
        "r5.wr.sw.bw.newline", "r5.wr.sw.pwbw.unflushed", "r5.wr.sw.pwbw.flushed", "r5.wr.sw.pwbw.closed",
        "r5.wr.sw.pwbw.autoflush", "r5.wr.sw.bw.flush.then", "r5.wr.sw.bw.close.then", "r5.wr.sw.il.bw.sw",
        "r5.wr.sw.il.bw.pw", "r5.wr.sw.il.sw.bw", "r5.wr.sw.il.bw.bw", "r5.wr.sw.il.bw.under", "r5.wr.baos.il.bw.osw",
        "r5.wr.baos.il.osw.bw", "r5.wr.baos.il.pw.osw", "r5.wr.baos.il.osw.ps", "r5.wr.file.il.bw.fw",
        "r5.wr.file.il.bw.osw", "r5.wr.file.il.fw.bw", "r5.wr.file.il.pw.fw", "r5.wr.sw.il.bw.sw.after",
        "r5.wr.sw.il.printf", "r5.wr.sw.il.append", "r5.ps.print.utf16", "r5.ps.print.utf16be", "r5.ps.print.utf8",
        "r5.ps.chars.utf16", "r5.ps.chars.utf16be", "r5.ps.chars.utf8", "r5.ps.printf.utf16", "r5.ps.printf.utf16be",
        "r5.ps.printf.utf8", "r5.ps.append.utf16", "r5.ps.append.utf16be", "r5.ps.append.utf8",
        "r5.ps.writestr.utf16", "r5.ps.writestr.utf16be", "r5.ps.writestr.utf8", "r5.ps.flush.utf16",
        "r5.ps.flush.utf16be", "r5.ps.flush.utf8", "r5.ps.close.utf16", "r5.ps.close.utf16be", "r5.ps.close.utf8",
        "r5.ps.mid.utf16", "r5.ps.mid.utf16be", "r5.ps.mid.utf8", "r5.ps.println.utf16", "r5.ps.println.utf16be",
        "r5.ps.println.utf8", "r5.ps.two.utf16", "r5.ps.two.utf16be", "r5.ps.two.utf8", "r5.wr.sw.bw.concat",
        "r5.wr.sw.bw.format", "r5.wr.sw.bw.sbappend", "r5.wr.sw.sw.close", "r5.wr.baos.sink.close",
        "r5.wr.file.il.ps.under", "r5.wr.baos.ps.shared",
        "r5.cl.fos.wint", "r5.cl.fos.wempty", "r5.cl.fos.wnullb", "r5.cl.fos.wbii0", "r5.cl.fos.wbii0off",
        "r5.cl.fos.wbiibad", "r5.cl.fos.wbiineg", "r5.cl.fos.wbiinull", "r5.cl.fos.wb", "r5.cl.fos.flush",
        "r5.cl.fos.close", "r5.cl.nos.wint", "r5.cl.nos.wempty", "r5.cl.nos.wnullb", "r5.cl.nos.wbii0",
        "r5.cl.nos.wbii0off", "r5.cl.nos.wbiibad", "r5.cl.nos.wbiineg", "r5.cl.nos.wbiinull", "r5.cl.nos.wb",
        "r5.cl.nos.flush", "r5.cl.nos.close", "r5.cl.osfos.wint", "r5.cl.osfos.wempty", "r5.cl.osfos.wnullb",
        "r5.cl.osfos.wbii0", "r5.cl.osfos.wbii0off", "r5.cl.osfos.wbiibad", "r5.cl.osfos.wbiineg",
        "r5.cl.osfos.wbiinull", "r5.cl.osfos.wb", "r5.cl.osfos.flush", "r5.cl.osfos.close", "r5.cl.ps.wint",
        "r5.cl.ps.wempty", "r5.cl.ps.wnullb", "r5.cl.ps.wbii0", "r5.cl.ps.wbii0off", "r5.cl.ps.wbiibad",
        "r5.cl.ps.wbiineg", "r5.cl.ps.wbiinull", "r5.cl.ps.wb", "r5.cl.ps.flush", "r5.cl.ps.close", "r5.cl.fw.wint",
        "r5.cl.fw.wstr", "r5.cl.fw.wstrempty", "r5.cl.fw.wstrnull", "r5.cl.fw.wstrii", "r5.cl.fw.wstrii0",
        "r5.cl.fw.wstriibad", "r5.cl.fw.wstriiover", "r5.cl.fw.wstriinull", "r5.cl.fw.wstriineg", "r5.cl.fw.wchars",
        "r5.cl.fw.wcharsempty", "r5.cl.fw.wcharsnull", "r5.cl.fw.wcharsii", "r5.cl.fw.wcharsii0",
        "r5.cl.fw.wcharsiibad", "r5.cl.fw.wcharsiinull", "r5.cl.fw.appendc", "r5.cl.fw.appendcs",
        "r5.cl.fw.appendnull", "r5.cl.fw.appendcsii", "r5.cl.fw.appendcsiibad", "r5.cl.fw.appendnullii",
        "r5.cl.fw.appendnulliibad", "r5.cl.fw.flush", "r5.cl.fw.close", "r5.cl.fw.newline", "r5.cl.osw.wint",
        "r5.cl.osw.wstr", "r5.cl.osw.wstrempty", "r5.cl.osw.wstrnull", "r5.cl.osw.wstrii", "r5.cl.osw.wstrii0",
        "r5.cl.osw.wstriibad", "r5.cl.osw.wstriiover", "r5.cl.osw.wstriinull", "r5.cl.osw.wstriineg",
        "r5.cl.osw.wchars", "r5.cl.osw.wcharsempty", "r5.cl.osw.wcharsnull", "r5.cl.osw.wcharsii",
        "r5.cl.osw.wcharsii0", "r5.cl.osw.wcharsiibad", "r5.cl.osw.wcharsiinull", "r5.cl.osw.appendc",
        "r5.cl.osw.appendcs", "r5.cl.osw.appendnull", "r5.cl.osw.appendcsii", "r5.cl.osw.appendcsiibad",
        "r5.cl.osw.appendnullii", "r5.cl.osw.appendnulliibad", "r5.cl.osw.flush", "r5.cl.osw.close",
        "r5.cl.osw.newline", "r5.cl.bw.wint", "r5.cl.bw.wstr", "r5.cl.bw.wstrempty", "r5.cl.bw.wstrnull",
        "r5.cl.bw.wstrii", "r5.cl.bw.wstrii0", "r5.cl.bw.wstriibad", "r5.cl.bw.wstriiover", "r5.cl.bw.wstriinull",
        "r5.cl.bw.wstriineg", "r5.cl.bw.wchars", "r5.cl.bw.wcharsempty", "r5.cl.bw.wcharsnull", "r5.cl.bw.wcharsii",
        "r5.cl.bw.wcharsii0", "r5.cl.bw.wcharsiibad", "r5.cl.bw.wcharsiinull", "r5.cl.bw.appendc",
        "r5.cl.bw.appendcs", "r5.cl.bw.appendnull", "r5.cl.bw.appendcsii", "r5.cl.bw.appendcsiibad",
        "r5.cl.bw.appendnullii", "r5.cl.bw.appendnulliibad", "r5.cl.bw.flush", "r5.cl.bw.close", "r5.cl.bw.newline",
        "r5.cl.bwsw.wint", "r5.cl.bwsw.wstr", "r5.cl.bwsw.wstrempty", "r5.cl.bwsw.wstrnull", "r5.cl.bwsw.wstrii",
        "r5.cl.bwsw.wstrii0", "r5.cl.bwsw.wstriibad", "r5.cl.bwsw.wstriiover", "r5.cl.bwsw.wstriinull",
        "r5.cl.bwsw.wstriineg", "r5.cl.bwsw.wchars", "r5.cl.bwsw.wcharsempty", "r5.cl.bwsw.wcharsnull",
        "r5.cl.bwsw.wcharsii", "r5.cl.bwsw.wcharsii0", "r5.cl.bwsw.wcharsiibad", "r5.cl.bwsw.wcharsiinull",
        "r5.cl.bwsw.appendc", "r5.cl.bwsw.appendcs", "r5.cl.bwsw.appendnull", "r5.cl.bwsw.appendcsii",
        "r5.cl.bwsw.appendcsiibad", "r5.cl.bwsw.appendnullii", "r5.cl.bwsw.appendnulliibad", "r5.cl.bwsw.flush",
        "r5.cl.bwsw.close", "r5.cl.bwsw.newline", "r5.cl.pw.wint", "r5.cl.pw.wstr", "r5.cl.pw.wstrempty",
        "r5.cl.pw.wstrnull", "r5.cl.pw.wstrii", "r5.cl.pw.wstrii0", "r5.cl.pw.wstriibad", "r5.cl.pw.wstriiover",
        "r5.cl.pw.wstriinull", "r5.cl.pw.wstriineg", "r5.cl.pw.wchars", "r5.cl.pw.wcharsempty", "r5.cl.pw.wcharsnull",
        "r5.cl.pw.wcharsii", "r5.cl.pw.wcharsii0", "r5.cl.pw.wcharsiibad", "r5.cl.pw.wcharsiinull",
        "r5.cl.pw.appendc", "r5.cl.pw.appendcs", "r5.cl.pw.appendnull", "r5.cl.pw.appendcsii",
        "r5.cl.pw.appendcsiibad", "r5.cl.pw.appendnullii", "r5.cl.pw.appendnulliibad", "r5.cl.pw.flush",
        "r5.cl.pw.close", "r5.cl.pw.newline", "r5.cl.pwsw.wint", "r5.cl.pwsw.wstr", "r5.cl.pwsw.wstrempty",
        "r5.cl.pwsw.wstrnull", "r5.cl.pwsw.wstrii", "r5.cl.pwsw.wstrii0", "r5.cl.pwsw.wstriibad",
        "r5.cl.pwsw.wstriiover", "r5.cl.pwsw.wstriinull", "r5.cl.pwsw.wstriineg", "r5.cl.pwsw.wchars",
        "r5.cl.pwsw.wcharsempty", "r5.cl.pwsw.wcharsnull", "r5.cl.pwsw.wcharsii", "r5.cl.pwsw.wcharsii0",
        "r5.cl.pwsw.wcharsiibad", "r5.cl.pwsw.wcharsiinull", "r5.cl.pwsw.appendc", "r5.cl.pwsw.appendcs",
        "r5.cl.pwsw.appendnull", "r5.cl.pwsw.appendcsii", "r5.cl.pwsw.appendcsiibad", "r5.cl.pwsw.appendnullii",
        "r5.cl.pwsw.appendnulliibad", "r5.cl.pwsw.flush", "r5.cl.pwsw.close", "r5.cl.pwsw.newline", "r5.cl.sw.wint",
        "r5.cl.sw.wstr", "r5.cl.sw.wstrempty", "r5.cl.sw.wstrnull", "r5.cl.sw.wstrii", "r5.cl.sw.wstrii0",
        "r5.cl.sw.wstriibad", "r5.cl.sw.wstriiover", "r5.cl.sw.wstriinull", "r5.cl.sw.wstriineg", "r5.cl.sw.wchars",
        "r5.cl.sw.wcharsempty", "r5.cl.sw.wcharsnull", "r5.cl.sw.wcharsii", "r5.cl.sw.wcharsii0",
        "r5.cl.sw.wcharsiibad", "r5.cl.sw.wcharsiinull", "r5.cl.sw.appendc", "r5.cl.sw.appendcs",
        "r5.cl.sw.appendnull", "r5.cl.sw.appendcsii", "r5.cl.sw.appendcsiibad", "r5.cl.sw.appendnullii",
        "r5.cl.sw.appendnulliibad", "r5.cl.sw.flush", "r5.cl.sw.close", "r5.cl.sw.newline", "r5.path.scanner.dot",
        "r5.path.scanner.plain", "r5.path.scanner.deep", "r5.path.scanner.dir.dot", "r5.path.fr.dot", "r5.path.fr.cs",
        "r5.path.fis.dot", "r5.path.walk.dot", "r5.path.walk.plain", "r5.path.list.dot", "r5.path.rs.dot",
        "r5.path.nbr.dot", "r5.path.nis.dot", "r5.ws.sb", "r5.ws.sbuf", "r5.ws.own", "r5.ws.sb.utf16",
        "r5.ws.sb.append", "r5.ws.sb.cs", "r5.ws.null", "r5.ws.list.sb", "r5.ws.list.sbuf", "r5.ws.surrogate",
        "r5.ws.sbempty", "r5.neg.sw", "r5.neg.sw0", "r5.neg.sw5", "r5.neg.baos", "r5.neg.baos0", "r5.neg.baos5",
        "r5.neg.swmin", "r5.neg.baosmin", "r5.cl.fost.wint", "r5.cl.fost.wempty", "r5.cl.fost.wnullb",
        "r5.cl.fost.wbii0off", "r5.cl.fost.wb", "r5.nul.fos.wempty", "r5.nul.fos.wnullb", "r5.nul.fos.wbiinull",
        "r5.nul.fos.wbiibad", "r5.nul.fos.wbiineg", "r5.nul.fos.wbii0off", "r5.nul.fos.wb", "r5.nul.nos.wempty",
        "r5.nul.nos.wnullb", "r5.nul.nos.wbiinull", "r5.nul.nos.wbiibad", "r5.nul.nos.wbiineg", "r5.nul.nos.wbii0off",
        "r5.nul.nos.wb", "r5.nul.fw.wcharsnull", "r5.nul.fw.wcharsiinull",
        "r5.nul.fw.wcharsempty", "r5.nul.osw.wcharsnull", "r5.nul.osw.wcharsiinull",
        "r5.nul.osw.wcharsempty", "r5.nul.bw.wcharsnull", "r5.nul.bw.wcharsiinull",
        "r5.nul.bw.wcharsempty", "r5.nul.bwsw.wcharsnull", "r5.nul.bwsw.wcharsiinull",
        "r5.nul.bwsw.wcharsempty", "r5.nul.pw.wcharsnull", "r5.nul.pw.wcharsiinull",
        "r5.nul.pw.wcharsempty", "r5.nul.pwsw.wcharsnull", "r5.nul.pwsw.wcharsiinull",
        "r5.nul.pwsw.wcharsempty", "r5.nul.sw.wcharsnull", "r5.nul.sw.wcharsiinull",
        "r5.nul.sw.wcharsempty",
    };

    static int files;

    static String text(String key) {
        switch (key) {
            case "ascii": return "A";
            case "bmp": return "é中";
            case "emoji": return "😀";
            case "lone": return "\ud800";
            case "crcr": return "a\rb\rc";
            case "cr_end": return "a\r";
            case "lfcr": return "a\n\rb";
            case "lfcr_only": return "\n\r";
            case "crlfcr": return "a\r\n\rb";
            case "lf": return "a\nb";
            case "crlf": return "a\r\nb";
            case "crlf_only": return "\r\n";
            case "cr_only": return "\r";
            case "lf_only": return "\n";
            case "mixed": return "a\rb\nc\r\nd\n\re";
            case "trailing": return "a\nb\n";
            case "double_crlf": return "a\r\n\r\nb";
            case "crcrlf": return "a\r\r\nb";
            case "lflf": return "a\n\nb";
            default: return "";
        }
    }

    static Charset cs(String name) {
        switch (name) {
            case "UTF-8": return StandardCharsets.UTF_8;
            case "UTF-16": return StandardCharsets.UTF_16;
            case "UTF-16BE": return StandardCharsets.UTF_16BE;
            case "UTF-16LE": return StandardCharsets.UTF_16LE;
            case "US-ASCII": return StandardCharsets.US_ASCII;
            default: return StandardCharsets.ISO_8859_1;
        }
    }

    static String hex(byte[] bytes) {
        String digits = "0123456789abcdef";
        StringBuilder out = new StringBuilder();
        for (byte value : bytes) {
            out.append(digits.charAt((value >> 4) & 15)).append(digits.charAt(value & 15));
        }
        return out.length() == 0 ? "-" : out.toString();
    }

    static String units(String value) {
        String digits = "0123456789abcdef";
        StringBuilder out = new StringBuilder();
        for (int i = 0; i < value.length(); i++) {
            char unit = value.charAt(i);
            out.append(digits.charAt((unit >> 12) & 15)).append(digits.charAt((unit >> 8) & 15))
                .append(digits.charAt((unit >> 4) & 15)).append(digits.charAt(unit & 15)).append(' ');
        }
        return out.length() == 0 ? "-" : out.toString().trim();
    }

    static String units(char[] chars, int length) {
        String digits = "0123456789abcdef";
        StringBuilder out = new StringBuilder();
        for (int i = 0; i < length; i++) {
            char unit = chars[i];
            out.append(digits.charAt((unit >> 12) & 15)).append(digits.charAt((unit >> 8) & 15))
                .append(digits.charAt((unit >> 4) & 15)).append(digits.charAt(unit & 15)).append(' ');
        }
        return out.length() == 0 ? "-" : out.toString().trim();
    }

    static int sum(byte[] bytes) {
        int result = 1;
        for (byte value : bytes) {
            result = 31 * result + value;
        }
        return result;
    }

    static Path path() {
        return Path.of("u1-" + (files++) + ".bin");
    }

    static String fileHex(Path path) throws Exception {
        String result = hex(Files.readAllBytes(path));
        Files.deleteIfExists(path);
        return result;
    }

    /**
     * Program subclasses of the writers and streams (`r6.*`): a subclass is the JDK class whose
     * constructor it ran. Appended after the other rows so their lines stay as they were.
     */
    static final String[] R6_ROUTES = {
        "r6.fos.named", "r6.fos.anon", "r6.fos.sub", "r6.fos.os", "r6.fos.range",
        "r6.fos.int", "r6.fos.empty", "r6.fos.null", "r6.fos.nullrange", "r6.fos.badrange",
        "r6.fos.closed.bytes", "r6.fos.closed.anon", "r6.fos.closed.empty", "r6.fos.closed.range", "r6.fos.closed.int",
        "r6.fos.closed.null", "r6.fos.rawafter", "r6.fos.two", "r6.fos.osw", "r6.bw.named.held",
        "r6.bw.anon.held", "r6.bw.sub.held", "r6.bw.named.interleave", "r6.bw.anon.interleave", "r6.bw.named.flushed",
        "r6.bw.anon.closed", "r6.bw.append.held", "r6.bw.newline.held", "r6.bw.pw.held", "r6.bw.closed.write",
        "r6.bw.closed.null", "r6.bw.baos.interleave", "r6.bw.over.anon", "r6.osw.anon.held", "r6.osw.anon.flushed",
        "r6.osw.anon.interleave", "r6.fw.anon.held", "r6.fw.anon.closed", "r6.pw.anon.held", "r6.pw.anon.flushed",
        "r6.ps.anon.text", "r6.ps.anon.utf16", "r6.sw.anon.tostring", "r6.sw.anon.append", "r6.sw.named.buffer",
        "r6.sw.override.tostring", "r6.sw.override.append", "r6.sw.override.writer", "r6.baos.anon.tostring", "r6.baos.anon.bytes",
        "r6.baos.anon.size", "r6.baos.getter.bytes", "r6.baos.anon.rawint", "r6.baos.anon.osw.held", "r6.baos.anon.osw.flushed",
        "r6.baos.override.bytes",
        "r6.bw.override.held", "r6.bw.override.closed", "r6.osw.anon.twice", "r6.osw.anon.rawfile", "r6.osw.anon.overps",
        "r6.ps.anon.file", "r6.open.fos.deleted", "r6.open.fw.deleted", "r6.open.fis.reader", "r6.sw.anon.under",
    };

    /** Strings whose text looks like a name, a path or an object's key: they are only text. */
    static final String[] R7_ROUTES = {
        "r7.ws.cont", "r7.ws.hash", "r7.ws.slash", "r7.ws.url", "r7.ws.json",
        "r7.ws.id", "r7.ws.tex", "r7.ws.enum", "r7.ws.typed", "r7.ws.file",
        "r7.ws.klass", "r7.ws.klasshash", "r7.ws.at", "r7.ws.indy", "r7.ws.stream",
        "r7.ws.sbkey", "r7.ws.path", "r7.ws.array", "r7.ws.payload", "r7.ws.holder",
        "r7.app.cont", "r7.app.hash", "r7.app.slash", "r7.app.url", "r7.app.json",
        "r7.app.id", "r7.app.tex", "r7.app.enum", "r7.app.typed", "r7.app.file",
        "r7.app.klass", "r7.app.klasshash", "r7.app.at", "r7.app.indy", "r7.app.stream",
        "r7.app.sbkey", "r7.app.path", "r7.app.array", "r7.app.payload", "r7.app.holder",
        "r7.cs.cont", "r7.cs.hash", "r7.cs.slash", "r7.cs.url", "r7.cs.json",
        "r7.cs.id", "r7.cs.tex", "r7.cs.enum", "r7.cs.typed", "r7.cs.file",
        "r7.cs.klass", "r7.cs.klasshash", "r7.cs.at", "r7.cs.indy", "r7.cs.stream",
        "r7.cs.sbkey", "r7.cs.path", "r7.cs.array", "r7.cs.payload", "r7.cs.holder",
        "r7.cl.fw.cont", "r7.cl.fw.hash", "r7.cl.fw.slash", "r7.cl.fw.url", "r7.cl.fw.json",
        "r7.cl.fw.id", "r7.cl.fw.tex", "r7.cl.fw.enum", "r7.cl.fw.typed", "r7.cl.fw.file",
        "r7.cl.fw.klass", "r7.cl.fw.klasshash", "r7.cl.fw.at", "r7.cl.fw.indy", "r7.cl.fw.stream",
        "r7.cl.fw.sbkey", "r7.cl.fw.path", "r7.cl.fw.array", "r7.cl.fw.payload", "r7.cl.fw.holder",
        "r7.cl.app.cont", "r7.cl.app.hash", "r7.cl.app.slash", "r7.cl.app.url", "r7.cl.app.json",
        "r7.cl.app.id", "r7.cl.app.tex", "r7.cl.app.enum", "r7.cl.app.typed", "r7.cl.app.file",
        "r7.cl.app.klass", "r7.cl.app.klasshash", "r7.cl.app.at", "r7.cl.app.indy", "r7.cl.app.stream",
        "r7.cl.app.sbkey", "r7.cl.app.path", "r7.cl.app.array", "r7.cl.app.payload", "r7.cl.app.holder",
        "r7.cl.bw.cont", "r7.cl.bw.hash", "r7.cl.bw.slash", "r7.cl.bw.url", "r7.cl.bw.json",
        "r7.cl.bw.id", "r7.cl.bw.tex", "r7.cl.bw.enum", "r7.cl.bw.typed", "r7.cl.bw.file",
        "r7.cl.bw.klass", "r7.cl.bw.klasshash", "r7.cl.bw.at", "r7.cl.bw.indy", "r7.cl.bw.stream",
        "r7.cl.bw.sbkey", "r7.cl.bw.path", "r7.cl.bw.array", "r7.cl.bw.payload", "r7.cl.bw.holder",
    };

    static String[][][] blocks;

    /**
     * The row blocks, in the order of the oracle: routes, charsets and texts of each. No table
     * of a row per element is kept: the runtime walks what the static fields hold when a call is
     * counted, up to 4096 references, and a table of 4374 rows is more than that.
     */
    static String[][][] blocks() {
        if (blocks != null) {
            return blocks;
        }
        String[] lone = {"lone"};
        String[] raw = {"raw"};
        String[] ascii = {"ascii"};
        blocks = new String[][][] {
            {ROUTES, CHARSETS, TEXTS},
            {SHAPE_ROUTES, SHAPE_CHARSETS, SHORT_TEXTS},
            {LONE_ROUTES, CHARSETS, lone},
            {REVIEW_ROUTES, SHAPE_CHARSETS, SHORT_TEXTS},
            {REVIEW_LONE_ROUTES, CHARSETS, lone},
            {FIX_FULL_ROUTES, CHARSETS, TEXTS},
            {FIX_CHARSET_ROUTES, CHARSETS, raw},
            {FIX_ROUTES, SHAPE_CHARSETS, SHORT_TEXTS},
            {R3_ROUTES, SHAPE_CHARSETS, SHORT_TEXTS},
            {LINE_ROUTES, LINE_CHARSETS, LINE_TEXTS},
            {CS_ROUTES, CS_NAMES, ascii},
            {R4_ROUTES, R4_CHARSETS, ascii},
            {R5_ROUTES, R4_CHARSETS, ascii},
            {R6_ROUTES, R4_CHARSETS, ascii},
            {R7_ROUTES, R4_CHARSETS, ascii},
        };
        return blocks;
    }

    public static int count() {
        int total = 0;
        for (String[][] block : blocks()) {
            total += block[0].length * block[1].length * block[2].length;
        }
        return total;
    }

    static String key(int index) {
        int left = index;
        for (String[][] block : blocks()) {
            int size = block[0].length * block[1].length * block[2].length;
            if (left < size) {
                int perRoute = block[1].length * block[2].length;
                String route = block[0][left / perRoute];
                String c = block[1][(left % perRoute) / block[2].length];
                String t = block[2][left % block[2].length];
                return route + "|" + c + "|" + t;
            }
            left -= size;
        }
        throw new IllegalArgumentException("row " + index);
    }

    public static String name(int index) {
        return key(index);
    }

    public static String row(int index) {
        String key = key(index);
        String[] part = key.split("\\|");
        String result;
        int firstFile = files;
        try {
            result = exec(part[0], part[1], text(part[2]));
        } catch (Throwable error) {
            result = "EXC " + error.getClass().getName() + ": " + error.getMessage();
        }
        for (int i = firstFile; i < files; i++) {
            try {
                Files.deleteIfExists(Path.of("u1-" + i + ".bin"));
            } catch (java.io.IOException error) {
                result = result + " (cleanup failed)";
            }
        }
        return key + "=" + result;
    }

    public static String run() {
        StringBuilder out = new StringBuilder();
        int total = count();
        for (int i = 0; i < total; i++) {
            out.append(row(i)).append('\n');
        }
        return out.toString();
    }

    public static void main(String[] args) {
        System.out.print(run());
    }

    static String exc(Throwable error) {
        return "EXC " + error.getClass().getName() + ": " + error.getMessage();
    }

    /** The class only, for exceptions whose message is the operating system's, in its locale. */
    static String excClass(Throwable error) {
        return "EXC " + error.getClass().getName();
    }

    static String state(Path path) throws IOException {
        return Files.exists(path) ? hex(Files.readAllBytes(path)) : "absent";
    }

    static String deleted(Path path) throws IOException {
        return " " + Files.deleteIfExists(path);
    }

    static String close(Writer writer) {
        try {
            writer.close();
            return "";
        } catch (Throwable error) {
            return " close:" + error.getClass().getName() + ":" + error.getMessage();
        }
    }

    static String close(OutputStream stream) {
        try {
            stream.close();
            return "";
        } catch (Throwable error) {
            return " close:" + error.getClass().getName() + ":" + error.getMessage();
        }
    }

    interface Opening {
        Object open() throws Exception;
    }

    /** What opening does: "no exception" (and the file it left, if any) or the exception. */
    static String open(Opening opening) throws Exception {
        return open("u1-nodir-zz/x", opening);
    }

    static String open(String probed, Opening opening) throws Exception {
        Object opened;
        try {
            opened = opening.open();
        } catch (java.io.FileNotFoundException | java.nio.file.FileSystemException error) {
            String text = error instanceof java.nio.file.NoSuchFileException
                ? exc(error) : excClass(error);
            return text + " " + (Files.exists(Path.of(probed)) ? "exists" : "absent");
        } catch (Exception error) {
            return exc(error);
        }
        if (opened instanceof Writer) {
            ((Writer) opened).close();
        } else if (opened instanceof OutputStream) {
            ((OutputStream) opened).close();
        }
        boolean left = Files.exists(Path.of(probed));
        Files.deleteIfExists(Path.of(probed));
        return "no exception " + (left ? "exists" : "absent");
    }

    static String readAll(Reader reader) throws IOException {
        char[] chars = new char[200];
        int length = 0;
        int next;
        // Bounded: a reader the runtime counts answers 0 for ever.
        while (length < chars.length && (next = reader.read()) >= 0) {
            chars[length++] = (char) next;
        }
        return units(chars, length);
    }

    static String readRaw(byte[] bytes, String c, boolean fileReader) throws Exception {
        Path path = path();
        Files.write(path, bytes);
        try (BufferedReader reader = new BufferedReader(fileReader
                ? new FileReader(path.toFile(), cs(c))
                : new InputStreamReader(new FileInputStream(path.toFile()), cs(c)))) {
            return readAll(reader);
        } catch (Exception error) {
            return exc(error);
        }
    }


    interface Call {
        Object call() throws Exception;
    }

    /** What a value a call returned looks like in a row. */
    static String describe(Object value) {
        if (value instanceof byte[]) {
            return hex((byte[]) value);
        }
        if (value instanceof String) {
            return units((String) value);
        }
        if (value instanceof List) {
            return "list" + ((List<?>) value).size();
        }
        if (value instanceof Boolean || value instanceof Integer || value instanceof Long) {
            return value.toString();
        }
        return "done";
    }

    /** The result of a call, or its exception: the class alone when the message is the system's. */
    static String attempt(Call call) {
        try {
            return "ok " + describe(call.call());
        } catch (java.nio.file.NoSuchFileException error) {
            return exc(error);
        } catch (java.io.FileNotFoundException | java.nio.file.FileSystemException error) {
            return excClass(error);
        } catch (java.nio.file.InvalidPathException error) {
            // The message holds the path, NUL included: the class says it.
            return excClass(error);
        } catch (Throwable error) {
            // A plain `IOException`'s message is the operating system's, in its locale, unless
            // the JDK wrote it.
            String message = error.getMessage();
            boolean jdkText = !error.getClass().equals(IOException.class) || message == null
                || message.equals("Stream closed") || message.equals("Stream Closed")
                || message.equals("Invalid file path");
            return jdkText ? exc(error) : excClass(error);
        }
    }

    static String readChars(Reader reader) throws IOException {
        StringBuilder out = new StringBuilder();
        int next;
        int guard = 0;
        while (guard++ < 200 && (next = reader.read()) >= 0) {
            out.append((char) next);
        }
        return units(out.toString());
    }

    static String lineList(BufferedReader reader) throws IOException {
        List<String> all = new java.util.ArrayList<>();
        String line;
        while (all.size() < 50 && (line = reader.readLine()) != null) {
            all.add(line);
        }
        StringBuilder out = new StringBuilder(all.size() + ":");
        for (String one : all) {
            out.append(' ').append(units(one));
            out.append(';');
        }
        return out.toString();
    }

    static byte[] malformed(String shape) {
        switch (shape) {
            case "a": return new byte[] {0x41, (byte) 0xe2, (byte) 0x82};
            case "b": return new byte[] {(byte) 0xe2, (byte) 0x82, 0x41};
            default: return new byte[] {(byte) 0xf4, (byte) 0x90, (byte) 0x80, (byte) 0x80};
        }
    }

    static String truncShape(int[] values) throws Exception {
        byte[] bytes = new byte[values.length];
        for (int i = 0; i < values.length; i++) {
            bytes[i] = (byte) values[i];
        }
        return readRaw(bytes, "UTF-8", true) + " / " + readRaw(bytes, "UTF-8", false);
    }

    static String exists(String name) {
        return Files.exists(Path.of(name)) ? "exists" : "absent";
    }

    static void rm(String... names) {
        for (String name : names) {
            try {
                Files.deleteIfExists(Path.of(name));
            } catch (IOException error) {
                // the row's cleanup says so
            }
        }
    }

    static String exec(String route, String c, String t) throws Exception {
        switch (route) {
            case "bos.osw.cs": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                Writer writer = new OutputStreamWriter(bytes, cs(c));
                writer.write(t);
                writer.close();
                return hex(bytes.toByteArray());
            }
            case "bos.osw.name": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                Writer writer = new OutputStreamWriter(bytes, c);
                writer.write(t);
                writer.close();
                return hex(bytes.toByteArray());
            }
            case "bos.osw.flush": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                Writer writer = new OutputStreamWriter(bytes, cs(c));
                writer.write(t);
                writer.flush();
                return hex(bytes.toByteArray());
            }
            case "bos.osw.unflushed": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                Writer writer = new OutputStreamWriter(bytes, cs(c));
                writer.write(t);
                return hex(bytes.toByteArray());
            }
            case "bos.buf": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                Writer writer = new BufferedWriter(new OutputStreamWriter(bytes, cs(c)));
                writer.write(t);
                writer.close();
                return hex(bytes.toByteArray());
            }
            case "bos.pw.osw": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                PrintWriter writer = new PrintWriter(new OutputStreamWriter(bytes, cs(c)));
                writer.print(t);
                writer.close();
                return hex(bytes.toByteArray());
            }
            case "bos.pw.cs": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                PrintWriter writer = new PrintWriter(bytes, false, cs(c));
                writer.print(t);
                writer.close();
                return hex(bytes.toByteArray());
            }
            case "bos.pw.println": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                PrintWriter writer = new PrintWriter(bytes, true, cs(c));
                writer.println(t);
                return hex(bytes.toByteArray());
            }
            case "bos.ps.cs": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                PrintStream stream = new PrintStream(bytes, true, cs(c));
                stream.print(t);
                stream.flush();
                return hex(bytes.toByteArray());
            }
            case "bos.ps.name": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                PrintStream stream = new PrintStream(bytes, true, c);
                stream.print(t);
                stream.flush();
                return hex(bytes.toByteArray());
            }
            case "bos.ps.println": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                PrintStream stream = new PrintStream(bytes, true, cs(c));
                stream.println(t);
                stream.println(t);
                return hex(bytes.toByteArray());
            }
            case "bos.ps.writebytes": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                PrintStream stream = new PrintStream(bytes, true, cs(c));
                stream.print(t);
                stream.write(0x41);
                stream.print(t);
                stream.flush();
                return hex(bytes.toByteArray());
            }
            case "bos.tostring.cs": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                Writer writer = new OutputStreamWriter(bytes, cs(c));
                writer.write(t);
                writer.close();
                return units(bytes.toString(cs(c)));
            }
            case "bos.tostring.name": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                Writer writer = new OutputStreamWriter(bytes, c);
                writer.write(t);
                writer.close();
                return units(bytes.toString(c));
            }
            case "bos.tostring": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                Writer writer = new OutputStreamWriter(bytes, cs(c));
                writer.write(t);
                writer.close();
                return units(bytes.toString());
            }
            case "bos.size": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                Writer writer = new OutputStreamWriter(bytes, cs(c));
                writer.write(t);
                writer.close();
                return Integer.toString(bytes.size());
            }
            case "bos.size.unflushed": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                Writer writer = new OutputStreamWriter(bytes, cs(c));
                writer.write(t);
                return Integer.toString(bytes.size());
            }
            case "bos.bytes.tostring": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                bytes.write(t.getBytes(cs(c)));
                return units(bytes.toString(cs(c))) + "/" + hex(bytes.toByteArray());
            }
            case "str.getbytes.cs":
                return hex(t.getBytes(cs(c)));
            case "str.getbytes.name":
                return hex(t.getBytes(c));
            case "bos.osw.multi": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                Writer writer = new OutputStreamWriter(bytes, cs(c));
                writer.write(t);
                writer.write(t);
                writer.write("Z");
                writer.close();
                return hex(bytes.toByteArray());
            }
            case "bos.osw.int": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                Writer writer = new OutputStreamWriter(bytes, cs(c));
                for (int i = 0; i < t.length(); i++) {
                    writer.write(t.charAt(i));
                }
                writer.write(0x41);
                writer.close();
                return hex(bytes.toByteArray());
            }
            case "bos.osw.chars": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                Writer writer = new OutputStreamWriter(bytes, cs(c));
                writer.write(t.toCharArray());
                writer.close();
                return hex(bytes.toByteArray());
            }
            case "bos.osw.range": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                Writer writer = new OutputStreamWriter(bytes, cs(c));
                writer.write("x" + t + "y", 1, t.length());
                writer.write(("x" + t + "y").toCharArray(), 1, t.length());
                writer.close();
                return hex(bytes.toByteArray());
            }
            case "bos.osw.append": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                Writer writer = new OutputStreamWriter(bytes, cs(c));
                writer.append(t).append('Z').append(t, 0, 1);
                writer.close();
                return hex(bytes.toByteArray());
            }
            case "bos.osw.closetwice": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                Writer writer = new OutputStreamWriter(bytes, cs(c));
                writer.write(t);
                writer.close();
                writer.close();
                return hex(bytes.toByteArray());
            }
            case "bos.osw.writeafterclose": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                Writer writer = new OutputStreamWriter(bytes, cs(c));
                writer.write(t);
                writer.close();
                try {
                    writer.write(t);
                } catch (java.io.IOException error) {
                    return hex(bytes.toByteArray()) + " " + error.getMessage();
                }
                return hex(bytes.toByteArray()) + " no-error";
            }
            case "bos.osw.reuse": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                Writer writer = new OutputStreamWriter(bytes, cs(c));
                writer.write(t);
                writer.flush();
                String first = hex(bytes.toByteArray());
                bytes.reset();
                writer.write(t);
                writer.flush();
                return first + " " + hex(bytes.toByteArray());
            }
            case "bos.osw.twowriters": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                Writer first = new OutputStreamWriter(bytes, cs(c));
                first.write(t);
                first.close();
                Writer second = new OutputStreamWriter(bytes, cs(c));
                second.write(t);
                second.close();
                return hex(bytes.toByteArray());
            }
            case "file.osw.nio.cs": {
                Path path = path();
                Writer writer = new OutputStreamWriter(Files.newOutputStream(path), cs(c));
                writer.write(t);
                writer.close();
                return fileHex(path);
            }
            case "file.osw.fos.cs": {
                Path path = path();
                Writer writer = new OutputStreamWriter(new FileOutputStream(path.toFile()), cs(c));
                writer.write(t);
                writer.close();
                return fileHex(path);
            }
            case "file.osw.name": {
                Path path = path();
                Writer writer = new OutputStreamWriter(Files.newOutputStream(path), c);
                writer.write(t);
                writer.close();
                return fileHex(path);
            }
            case "file.bw.nio": {
                Path path = path();
                Writer writer = Files.newBufferedWriter(path, cs(c));
                writer.write(t);
                writer.close();
                return fileHex(path);
            }
            case "file.writestring": {
                Path path = path();
                Files.writeString(path, t, cs(c));
                return fileHex(path);
            }
            case "file.filewriter": {
                Path path = path();
                Writer writer = new FileWriter(path.toFile(), cs(c));
                writer.write(t);
                writer.close();
                return fileHex(path);
            }
            case "file.pw.file.cs": {
                Path path = path();
                PrintWriter writer = new PrintWriter(path.toFile(), cs(c));
                writer.print(t);
                writer.close();
                return fileHex(path);
            }
            case "file.pw.name": {
                Path path = path();
                PrintWriter writer = new PrintWriter(path.toString(), c);
                writer.print(t);
                writer.close();
                return fileHex(path);
            }
            case "file.ps.fos": {
                Path path = path();
                PrintStream stream = new PrintStream(new FileOutputStream(path.toFile()), true, cs(c));
                stream.print(t);
                stream.close();
                return fileHex(path);
            }
            case "file.osw.flush": {
                Path path = path();
                Writer writer = new OutputStreamWriter(Files.newOutputStream(path), cs(c));
                writer.write(t);
                writer.flush();
                String result = hex(Files.readAllBytes(path));
                writer.close();
                Files.deleteIfExists(path);
                return result;
            }
            case "file.osw.unflushed": {
                Path path = path();
                Writer writer = new OutputStreamWriter(Files.newOutputStream(path), cs(c));
                writer.write(t);
                String result = hex(Files.readAllBytes(path));
                writer.close();
                Files.deleteIfExists(path);
                return result;
            }
            case "file.osw.multi": {
                Path path = path();
                Writer writer = new OutputStreamWriter(Files.newOutputStream(path), cs(c));
                writer.write(t);
                writer.write(t);
                writer.write("Z");
                writer.close();
                return fileHex(path);
            }
            case "file.osw.append": {
                Path path = path();
                Files.write(path, new byte[] {0x7e});
                Writer writer = new OutputStreamWriter(
                    Files.newOutputStream(path, StandardOpenOption.APPEND), cs(c));
                writer.write(t);
                writer.close();
                return fileHex(path);
            }
            case "file.osw.twowriters": {
                Path path = path();
                Writer first = new OutputStreamWriter(Files.newOutputStream(path), cs(c));
                first.write(t);
                first.close();
                Writer second = new OutputStreamWriter(
                    Files.newOutputStream(path, StandardOpenOption.APPEND), cs(c));
                second.write(t);
                second.close();
                return fileHex(path);
            }
            case "file.osw.truncate": {
                Path path = path();
                Files.write(path, new byte[] {0x7e, 0x7e, 0x7e, 0x7e, 0x7e, 0x7e, 0x7e, 0x7e});
                Writer writer = new OutputStreamWriter(Files.newOutputStream(path), cs(c));
                writer.write(t);
                writer.close();
                return fileHex(path);
            }
            case "bos.raw.int": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                bytes.write(0x41);
                bytes.write(0xC8);
                bytes.write(-1);
                return hex(bytes.toByteArray());
            }
            case "bos.raw.bytes": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                bytes.write(t.getBytes(cs(c)));
                return hex(bytes.toByteArray());
            }
            case "bos.raw.range": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                byte[] data = t.getBytes(cs(c));
                bytes.write(data, 0, data.length);
                bytes.writeBytes(data);
                return hex(bytes.toByteArray());
            }
            case "bos.raw.mixed": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                Writer writer = new OutputStreamWriter(bytes, cs(c));
                writer.write(t);
                writer.flush();
                bytes.write(0x41);
                writer.write(t);
                writer.flush();
                return hex(bytes.toByteArray());
            }
            case "bos.raw.afterclose": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                bytes.close();
                bytes.write(0x41);
                return hex(bytes.toByteArray());
            }
            case "bos.osw.intbig": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                Writer writer = new OutputStreamWriter(bytes, cs(c));
                writer.write(0x1F600);
                writer.write(0x10041);
                writer.close();
                return hex(bytes.toByteArray());
            }
            case "bos.osw.chars.split": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                Writer writer = new OutputStreamWriter(bytes, cs(c));
                for (int i = 0; i < t.length(); i++) {
                    writer.write(new char[] {t.charAt(i)}, 0, 1);
                }
                writer.close();
                return hex(bytes.toByteArray());
            }
            case "bos.osw.append.chars": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                Writer writer = new OutputStreamWriter(bytes, cs(c));
                for (int i = 0; i < t.length(); i++) {
                    writer.append(t.charAt(i));
                }
                writer.close();
                return hex(bytes.toByteArray());
            }
            case "bos.osw.range.bad": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                Writer writer = new OutputStreamWriter(bytes, cs(c));
                String result = "";
                try {
                    writer.write("abc", 2, 5);
                } catch (IndexOutOfBoundsException error) {
                    result = error.getClass().getName();
                }
                writer.close();
                return result + " " + hex(bytes.toByteArray());
            }
            case "bos.pw.kinds": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                PrintWriter writer = new PrintWriter(bytes, true, cs(c));
                writer.print('Z');
                writer.print(65);
                writer.print(true);
                writer.print(new char[] {'q', 'r'});
                writer.print((Object) t);
                writer.print(1.5);
                writer.print(7L);
                writer.println();
                return hex(bytes.toByteArray());
            }
            case "bos.ps.kinds": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                PrintStream stream = new PrintStream(bytes, true, cs(c));
                stream.print('Z');
                stream.print(65);
                stream.print(true);
                stream.print(new char[] {'q', 'r'});
                stream.print((Object) t);
                stream.print(1.5);
                stream.print(7L);
                stream.println();
                stream.println(new char[] {'s'});
                return hex(bytes.toByteArray());
            }
            case "bos.pw.printf": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                PrintWriter writer = new PrintWriter(bytes, true, cs(c));
                writer.printf("%s|%d%n", t, 5);
                return hex(bytes.toByteArray());
            }
            case "bos.pw.buf": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                PrintWriter writer = new PrintWriter(new BufferedWriter(new OutputStreamWriter(bytes, cs(c))));
                writer.print(t);
                writer.close();
                return hex(bytes.toByteArray());
            }
            case "bos.osw.flushafterclose": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                Writer writer = new OutputStreamWriter(bytes, cs(c));
                writer.write(t);
                writer.close();
                try {
                    writer.flush();
                } catch (java.io.IOException error) {
                    return hex(bytes.toByteArray()) + " " + error.getMessage();
                }
                return hex(bytes.toByteArray()) + " no-error";
            }
            case "bos.pw.afterclose": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                PrintWriter writer = new PrintWriter(bytes, true, cs(c));
                writer.print(t);
                writer.close();
                writer.print(t);
                return hex(bytes.toByteArray()) + " " + writer.checkError();
            }
            case "bos.ps.afterclose": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                PrintStream stream = new PrintStream(bytes, true, cs(c));
                stream.print(t);
                stream.close();
                stream.print(t);
                return hex(bytes.toByteArray()) + " " + stream.checkError();
            }
            case "bos.osw.innerflush": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                Writer inner = new OutputStreamWriter(bytes, cs(c));
                Writer outer = new BufferedWriter(inner);
                outer.write(t);
                inner.flush();
                String before = hex(bytes.toByteArray());
                outer.flush();
                return before + " " + hex(bytes.toByteArray());
            }
            case "bos.osw.big": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                Writer writer = new OutputStreamWriter(bytes, cs(c));
                StringBuilder big = new StringBuilder();
                for (int i = 0; i < 9000; i++) {
                    big.append('A');
                }
                writer.write(big.toString());
                int before = bytes.size();
                writer.close();
                return before + " " + bytes.size();
            }
            case "bos.default.osw": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                Writer writer = new OutputStreamWriter(bytes);
                writer.write(t);
                writer.close();
                return hex(bytes.toByteArray());
            }
            case "bos.default.pw": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                PrintWriter writer = new PrintWriter(bytes);
                writer.print(t);
                writer.close();
                return hex(bytes.toByteArray());
            }
            case "bos.default.ps": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                PrintStream stream = new PrintStream(bytes);
                stream.print(t);
                stream.flush();
                return hex(bytes.toByteArray());
            }
            case "str.getbytes.default":
                return hex(t.getBytes());
            case "file.ps.unflushed": {
                Path path = path();
                PrintStream stream = new PrintStream(new FileOutputStream(path.toFile()), false, cs(c));
                stream.print(t);
                String before = hex(Files.readAllBytes(path));
                stream.close();
                return before + " " + fileHex(path);
            }
            case "file.osw.big": {
                Path path = path();
                Writer writer = new OutputStreamWriter(Files.newOutputStream(path), cs(c));
                StringBuilder big = new StringBuilder();
                for (int i = 0; i < 9000; i++) {
                    big.append('A');
                }
                writer.write(big.toString());
                long before = Files.readAllBytes(path).length;
                writer.close();
                long after = Files.readAllBytes(path).length;
                Files.deleteIfExists(path);
                return before + " " + after;
            }
            case "sw.close.write": {
                java.io.StringWriter writer = new java.io.StringWriter();
                writer.write(t);
                writer.close();
                writer.write("Z");
                return units(writer.toString());
            }
            case "bos.osw.name.lower": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                Writer writer = new OutputStreamWriter(bytes, c.toLowerCase());
                writer.write(t);
                writer.close();
                return hex(bytes.toByteArray());
            }
            case "bos.osw.name.alias": {
                String alias;
                switch (c) {
                    case "UTF-8": alias = "UTF8"; break;
                    case "UTF-16": alias = "UTF_16"; break;
                    case "UTF-16BE": alias = "UTF_16BE"; break;
                    case "UTF-16LE": alias = "UTF_16LE"; break;
                    case "US-ASCII": alias = "ascii"; break;
                    default: alias = "latin1"; break;
                }
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                Writer writer = new OutputStreamWriter(bytes, alias);
                writer.write(t);
                writer.close();
                return hex(bytes.toByteArray());
            }
            case "bos.osw.other.name": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                Writer writer = new OutputStreamWriter(bytes, "windows-1252");
                writer.write(t);
                writer.close();
                return hex(bytes.toByteArray());
            }
            case "bos.osw.utf32": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                Writer writer = new OutputStreamWriter(bytes, "UTF-32");
                writer.write(t);
                writer.close();
                return hex(bytes.toByteArray());
            }
            case "bos.pw.noflush": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                PrintWriter writer = new PrintWriter(bytes, false, cs(c));
                writer.println(t);
                return hex(bytes.toByteArray());
            }
            case "bos.pw.checkerror": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                PrintWriter writer = new PrintWriter(bytes, false, cs(c));
                writer.print(t);
                boolean trouble = writer.checkError();
                return hex(bytes.toByteArray()) + " " + trouble;
            }
            case "bos.buf.flush": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                BufferedWriter writer = new BufferedWriter(new OutputStreamWriter(bytes, cs(c)));
                writer.write(t);
                writer.newLine();
                writer.flush();
                return hex(bytes.toByteArray());
            }
            case "sw.append": {
                java.io.StringWriter writer = new java.io.StringWriter();
                writer.append(t).append('Z').append(t, 0, t.length() > 1 ? 2 : t.length());
                return units(writer.toString());
            }
            case "sw.pw.kinds": {
                java.io.StringWriter sink = new java.io.StringWriter();
                PrintWriter writer = new PrintWriter(sink);
                writer.print('Z');
                writer.print(65);
                writer.print(new char[] {'q', 'r'});
                writer.print((Object) t);
                writer.println();
                writer.flush();
                return units(sink.toString());
            }
            case "bos.osw.bigclose": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                Writer writer = new OutputStreamWriter(bytes, cs(c));
                for (int i = 0; i < 90; i++) {
                    writer.write("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA");
                }
                writer.close();
                return Integer.toString(bytes.size());
            }
            case "file.osw.bigclose": {
                Path path = path();
                Writer writer = new OutputStreamWriter(Files.newOutputStream(path), cs(c));
                for (int i = 0; i < 90; i++) {
                    writer.write("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA");
                }
                writer.close();
                long size = Files.readAllBytes(path).length;
                Files.deleteIfExists(path);
                return Long.toString(size);
            }
            case "file.pw.autoflush.fos": {
                Path path = path();
                PrintWriter writer = new PrintWriter(new FileOutputStream(path.toFile()), true, cs(c));
                writer.println(t);
                String before = hex(Files.readAllBytes(path)) + " " + path.toFile().length();
                writer.close();
                return before + " " + fileHex(path);
            }
            case "file.pw.autoflush.fw": {
                Path path = path();
                PrintWriter writer = new PrintWriter(new FileWriter(path.toFile(), cs(c)), true);
                writer.println(t);
                String before = hex(Files.readAllBytes(path)) + " " + Files.readAllBytes(path).length;
                writer.close();
                return before + " " + fileHex(path);
            }
            case "file.pw.printf.autoflush": {
                Path path = path();
                PrintWriter writer = new PrintWriter(new FileWriter(path.toFile(), cs(c)), true);
                writer.printf("%s", t);
                String before = hex(Files.readAllBytes(path));
                writer.close();
                return before + " " + fileHex(path);
            }
            case "file.pw.checkerror": {
                Path path = path();
                PrintWriter writer = new PrintWriter(path.toFile(), cs(c));
                writer.print(t);
                boolean error = writer.checkError();
                String before = hex(Files.readAllBytes(path)) + " " + error;
                writer.close();
                return before + " " + fileHex(path);
            }
            case "file.pw.noautoflush": {
                Path path = path();
                PrintWriter writer = new PrintWriter(new FileWriter(path.toFile(), cs(c)), false);
                writer.println(t);
                String before = hex(Files.readAllBytes(path)) + " " + path.toFile().length();
                writer.close();
                return before + " " + fileHex(path);
            }
            case "file.ws.append.twice": {
                Path path = path();
                Files.writeString(path, t, cs(c), StandardOpenOption.CREATE, StandardOpenOption.APPEND);
                Files.writeString(path, t, cs(c), StandardOpenOption.CREATE, StandardOpenOption.APPEND);
                return path.toFile().length() + " " + fileHex(path);
            }
            case "file.ws.append.u8": {
                Path path = path();
                Files.writeString(path, t, cs(c));
                Files.writeString(path, "é", StandardOpenOption.APPEND);
                return fileHex(path);
            }
            case "file.ws.append.cs.after.u8": {
                Path path = path();
                Files.writeString(path, "é");
                Files.writeString(path, t, cs(c), StandardOpenOption.APPEND);
                return fileHex(path);
            }
            case "file.fw.append.default": {
                Path path = path();
                Writer first = new FileWriter(path.toFile(), cs(c));
                first.write(t);
                first.close();
                Writer second = new FileWriter(path.toFile(), true);
                second.write("é");
                second.close();
                return fileHex(path);
            }
            case "file.fw.cs.append.twice": {
                Path path = path();
                Writer first = new FileWriter(path.toFile(), cs(c), true);
                first.write(t);
                first.close();
                Writer second = new FileWriter(path.toFile(), cs(c), true);
                second.write(t);
                second.close();
                return path.toFile().length() + " " + fileHex(path);
            }
            case "file.fw.cs.append.pre": {
                Path path = path();
                Files.write(path, new byte[] {0x41});
                Writer writer = new FileWriter(path.toFile(), cs(c), true);
                writer.write(t);
                writer.close();
                return path.toFile().length() + " " + fileHex(path);
            }
            case "file.fw.cs.append.str": {
                Path path = path();
                Writer first = new FileWriter(path.toString(), cs(c), true);
                first.write(t);
                first.close();
                Writer second = new FileWriter(path.toString(), cs(c), true);
                second.write("Z");
                second.close();
                return fileHex(path);
            }
            case "file.bw.nio.append.twice": {
                Path path = path();
                Writer first = Files.newBufferedWriter(path, cs(c), StandardOpenOption.CREATE, StandardOpenOption.APPEND);
                first.write(t);
                first.close();
                Writer second = Files.newBufferedWriter(path, cs(c), StandardOpenOption.CREATE, StandardOpenOption.APPEND);
                second.write(t);
                second.close();
                return fileHex(path);
            }
            case "file.fw.cs.append.false": {
                Path path = path();
                Files.write(path, new byte[] {0x41});
                Writer writer = new FileWriter(path.toFile(), cs(c), false);
                writer.write(t);
                writer.close();
                return fileHex(path);
            }
            case "file.bw.bos.fos": {
                Path path = path();
                Writer writer = new BufferedWriter(new OutputStreamWriter(
                    new BufferedOutputStream(new FileOutputStream(path.toFile())), cs(c)));
                writer.write(t);
                writer.close();
                return path.toFile().length() + " " + fileHex(path);
            }
            case "file.dos.osw": {
                Path path = path();
                Writer writer = new OutputStreamWriter(
                    new DataOutputStream(new FileOutputStream(path.toFile())), cs(c));
                writer.write(t);
                writer.close();
                return fileHex(path);
            }
            case "file.pw.bos": {
                Path path = path();
                PrintWriter writer = new PrintWriter(
                    new BufferedOutputStream(new FileOutputStream(path.toFile())), false, cs(c));
                writer.print(t);
                writer.close();
                return fileHex(path);
            }
            case "bos.filter.osw": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                Writer writer = new OutputStreamWriter(new FilterOutputStream(bytes), cs(c));
                writer.write(t);
                writer.flush();
                return hex(bytes.toByteArray()) + " " + bytes.size();
            }
            case "bos.gzip.osw": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                java.util.zip.GZIPOutputStream gzip = new java.util.zip.GZIPOutputStream(bytes);
                Writer writer = new OutputStreamWriter(gzip, cs(c));
                writer.write(t);
                writer.close();
                return Integer.toString(bytes.size() > 0 ? 1 : 0);
            }
            case "bos.anon.osw": {
                final ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                Writer writer = new OutputStreamWriter(new OutputStream() {
                    @Override public void write(int b) {
                        bytes.write(b);
                    }
                }, cs(c));
                writer.write(t);
                writer.flush();
                return hex(bytes.toByteArray());
            }
            case "file.bw.bos.close": {
                Path path = path();
                Writer writer = new BufferedWriter(new OutputStreamWriter(
                    new BufferedOutputStream(new FileOutputStream(path.toFile())), cs(c)));
                writer.write(t);
                writer.close();
                return fileHex(path);
            }
            case "file.ps.bos": {
                Path path = path();
                PrintStream stream = new PrintStream(new BufferedOutputStream(new FileOutputStream(path.toFile())), false, cs(c));
                stream.print(t);
                stream.close();
                return fileHex(path);
            }
            case "bos.osw.innerwrite": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                Writer inner = new OutputStreamWriter(bytes, cs(c));
                Writer outer = new BufferedWriter(inner);
                outer.write(t);
                outer.close();
                try {
                    inner.write("B");
                    inner.flush();
                } catch (java.io.IOException error) {
                    return hex(bytes.toByteArray()) + " " + error.getMessage();
                }
                return hex(bytes.toByteArray()) + " no-error";
            }
            case "bos.osw.innerflush.after": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                Writer inner = new OutputStreamWriter(bytes, cs(c));
                Writer outer = new BufferedWriter(inner);
                outer.write(t);
                outer.close();
                try {
                    inner.flush();
                } catch (java.io.IOException error) {
                    return hex(bytes.toByteArray()) + " " + error.getMessage();
                }
                return hex(bytes.toByteArray()) + " no-error";
            }
            case "file.fw.innerwrite": {
                Path path = path();
                FileWriter inner = new FileWriter(path.toFile(), cs(c));
                Writer outer = new BufferedWriter(inner);
                outer.write(t);
                outer.close();
                try {
                    inner.write("b");
                    inner.close();
                } catch (java.io.IOException error) {
                    return error.getMessage() + " " + fileHex(path);
                }
                return "no-error " + fileHex(path);
            }
            case "file.osw.fosclose": {
                Path path = path();
                FileOutputStream stream = new FileOutputStream(path.toFile());
                Writer writer = new OutputStreamWriter(stream, cs(c));
                writer.write(t);
                writer.close();
                try {
                    stream.write(66);
                } catch (java.io.IOException error) {
                    return error.getMessage() + " " + fileHex(path);
                }
                return "no-error " + fileHex(path);
            }
            case "file.pw.innerwrite": {
                Path path = path();
                Writer inner = new OutputStreamWriter(new FileOutputStream(path.toFile()), cs(c));
                PrintWriter outer = new PrintWriter(inner);
                outer.print(t);
                outer.close();
                try {
                    inner.write("B");
                    inner.flush();
                } catch (java.io.IOException error) {
                    return error.getMessage() + " " + fileHex(path);
                }
                return "no-error " + fileHex(path);
            }
            case "bos.osw.outerafterinner": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                Writer inner = new OutputStreamWriter(bytes, cs(c));
                Writer outer = new BufferedWriter(inner);
                outer.write(t);
                inner.close();
                try {
                    outer.write("b");
                    outer.flush();
                } catch (java.io.IOException error) {
                    return hex(bytes.toByteArray()) + " " + error.getMessage();
                }
                return hex(bytes.toByteArray()) + " no-error";
            }
            case "sw.pw.innerwrite": {
                java.io.StringWriter inner = new java.io.StringWriter();
                PrintWriter outer = new PrintWriter(inner);
                outer.print(t);
                outer.close();
                inner.write("B");
                return units(inner.toString());
            }
            case "file.fw.length.big": {
                Path path = path();
                FileWriter writer = new FileWriter(path.toFile(), cs(c));
                writer.write("a".repeat(9000));
                long length = path.toFile().length();
                writer.close();
                long size = Files.readAllBytes(path).length;
                Files.deleteIfExists(path);
                return length + " " + size;
            }
            case "file.bw.length.big": {
                Path path = path();
                Writer writer = Files.newBufferedWriter(path, cs(c));
                writer.write("a".repeat(20000));
                long length = path.toFile().length();
                writer.close();
                long size = Files.readAllBytes(path).length;
                Files.deleteIfExists(path);
                return length + " " + size;
            }
            case "file.pw.length.big": {
                Path path = path();
                PrintWriter writer = new PrintWriter(path.toFile(), cs(c));
                writer.print("a".repeat(20000));
                long length = path.toFile().length();
                writer.close();
                long size = Files.readAllBytes(path).length;
                Files.deleteIfExists(path);
                return length + " " + size;
            }
            case "file.fw.length.small": {
                Path path = path();
                FileWriter writer = new FileWriter(path.toFile(), cs(c));
                writer.write(t);
                long before = path.toFile().length();
                writer.close();
                return before + " " + path.toFile().length();
            }
            case "file.fw.lines.unflushed": {
                Path path = path();
                FileWriter writer = new FileWriter(path.toFile(), cs(c));
                writer.write("abc");
                long lines = Files.lines(path).count();
                writer.close();
                return Long.toString(lines);
            }
            case "file.bw.fw.innerflush": {
                Path path = path();
                FileWriter inner = new FileWriter(path.toFile(), cs(c));
                Writer outer = new BufferedWriter(inner);
                outer.write(t);
                inner.flush();
                String before = hex(Files.readAllBytes(path));
                outer.close();
                return before + " " + fileHex(path);
            }
            case "file.empty.lines": {
                Path path = path();
                Files.writeString(path, "");
                long lines = Files.lines(path).count();
                return lines + " " + Files.readAllLines(path).size();
            }
            case "bos.osw.nullname": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                Writer writer = new OutputStreamWriter(bytes, (String) null);
                writer.write("A");
                writer.close();
                return hex(bytes.toByteArray());
            }
            case "bos.osw.nullcs": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                Writer writer = new OutputStreamWriter(bytes, (Charset) null);
                writer.write("A");
                writer.close();
                return hex(bytes.toByteArray());
            }
            case "bos.ps.nullname": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                PrintStream stream = new PrintStream(bytes, true, (String) null);
                stream.print("A");
                return hex(bytes.toByteArray());
            }
            case "bos.ps.nullcs": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                PrintStream stream = new PrintStream(bytes, true, (Charset) null);
                stream.print("A");
                return hex(bytes.toByteArray());
            }
            case "file.pw.badname": {
                Path path = path();
                PrintWriter writer = new PrintWriter(path.toString(), "nope");
                writer.print("A");
                writer.close();
                return fileHex(path);
            }
            case "file.ps.badname": {
                Path path = path();
                PrintStream stream = new PrintStream(path.toString(), "nope");
                stream.print("A");
                stream.close();
                return fileHex(path);
            }
            case "bos.osw.badname": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                Writer writer = new OutputStreamWriter(bytes, "nope");
                writer.write("A");
                writer.close();
                return hex(bytes.toByteArray());
            }
            case "bos.osw.nullwrite": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                Writer writer = new OutputStreamWriter(bytes, cs(c));
                writer.write((String) null);
                writer.close();
                return hex(bytes.toByteArray());
            }
            case "bos.bw.nullwrite": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                Writer writer = new BufferedWriter(new OutputStreamWriter(bytes, cs(c)));
                writer.write((String) null);
                writer.close();
                return hex(bytes.toByteArray());
            }
            case "bos.pw.nullwrite": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                PrintWriter writer = new PrintWriter(bytes, false, cs(c));
                writer.write((String) null);
                writer.close();
                return hex(bytes.toByteArray());
            }
            case "file.ps.string.truncate": {
                Path path = path();
                Files.write(path, new byte[] {1, 2, 3});
                PrintStream stream = new PrintStream(path.toString());
                String before = hex(Files.readAllBytes(path));
                stream.close();
                return before;
            }
            case "bos.osw.getencoding.closed": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                OutputStreamWriter writer = new OutputStreamWriter(bytes, cs(c));
                writer.write(t);
                writer.close();
                return String.valueOf(writer.getEncoding());
            }
            case "file.ps.loop": {
                Path path = path();
                PrintStream stream = new PrintStream(new FileOutputStream(path.toFile()), false, cs(c));
                for (int i = 0; i < 700; i++) {
                    stream.println(t + i);
                }
                String before = path.toFile().length() + " " + sum(Files.readAllBytes(path));
                stream.close();
                return before + " " + sum(Files.readAllBytes(path));
            }
            case "file.nio.pw.noflush.close": {
                Path path = path();
                java.io.OutputStream stream = Files.newOutputStream(path);
                PrintWriter writer = new PrintWriter(stream, false, cs(c));
                writer.print(t);
                stream.close();
                return fileHex(path);
            }
            case "file.nio.pw.flush.close": {
                Path path = path();
                java.io.OutputStream stream = Files.newOutputStream(path);
                PrintWriter writer = new PrintWriter(stream, false, cs(c));
                writer.print(t);
                writer.flush();
                stream.close();
                return fileHex(path);
            }
            case "file.lines.shapes": {
                String[] texts = {"", "a", "a\n", "a\n\n", "a\r\nb", "a\rb", "\n", "\r\n", "a\n\nb\n"};
                StringBuilder out = new StringBuilder();
                for (String text : texts) {
                    Path path = path();
                    Files.writeString(path, text);
                    long count = Files.lines(path).count();
                    out.append(count).append(Files.readAllLines(path)).append(';');
                    Files.deleteIfExists(path);
                }
                return out.toString();
            }
            case "file.bw.nio.write.create": {
                Path path = path();
                Files.write(path, new byte[] {0x7e, 0x7e, 0x7e, 0x7e, 0x7e, 0x7e, 0x7e, 0x7e, 0x7e, 0x7e});
                Writer writer = Files.newBufferedWriter(path, cs(c), StandardOpenOption.WRITE, StandardOpenOption.CREATE);
                writer.write(t);
                writer.close();
                return fileHex(path);
            }
            case "file.bw.nio.create.truncate": {
                Path path = path();
                Files.write(path, new byte[] {0x7e, 0x7e, 0x7e, 0x7e, 0x7e, 0x7e, 0x7e, 0x7e, 0x7e, 0x7e});
                Writer writer = Files.newBufferedWriter(path, cs(c), StandardOpenOption.CREATE, StandardOpenOption.TRUNCATE_EXISTING);
                writer.write(t);
                writer.close();
                return fileHex(path);
            }
            case "bos.osw.getencoding": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                OutputStreamWriter writer = new OutputStreamWriter(bytes, cs(c));
                return String.valueOf(writer.getEncoding());
            }
            case "bos.osw.valueof.lone": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                Writer writer = new OutputStreamWriter(bytes, cs(c));
                writer.write(String.valueOf((char) 0xd83d));
                writer.close();
                return hex(bytes.toByteArray());
            }
            case "bos.osw.substring.lone": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                Writer writer = new OutputStreamWriter(bytes, cs(c));
                writer.write("😀".substring(0, 1));
                writer.close();
                return hex(bytes.toByteArray());
            }
            case "bos.ps.printobj.lone": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                PrintStream stream = new PrintStream(bytes, false, cs(c));
                stream.print((Object) String.valueOf((char) 0xd83d));
                return hex(bytes.toByteArray());
            }
            case "bos.ps.printf.lone": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                PrintStream stream = new PrintStream(bytes, false, cs(c));
                stream.printf("%s", String.valueOf((char) 0xd83d));
                return hex(bytes.toByteArray());
            }
            case "bos.pw.valueof.lone": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                PrintWriter writer = new PrintWriter(bytes, false, cs(c));
                writer.print((Object) String.valueOf((char) 0xd83d));
                writer.close();
                return hex(bytes.toByteArray());
            }
            case "bos.osw.builder.lone": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                Writer writer = new OutputStreamWriter(bytes, cs(c));
                writer.write(new StringBuilder().append((char) (0xd800 + c.length())).toString());
                writer.close();
                return hex(bytes.toByteArray());
            }
            case "bos.osw.newstring.lone": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                Writer writer = new OutputStreamWriter(bytes, cs(c));
                writer.write(new String(new char[] {(char) (0xd800 + c.length())}));
                writer.close();
                return hex(bytes.toByteArray());
            }
            case "bos.osw.chartostring.lone": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                Writer writer = new OutputStreamWriter(bytes, cs(c));
                writer.write(Character.toString((char) (0xd800 + c.length())));
                writer.close();
                return hex(bytes.toByteArray());
            }
            case "bos.osw.concat.lone": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                Writer writer = new OutputStreamWriter(bytes, cs(c));
                char half = (char) (0xd800 + c.length());
                writer.write("" + half);
                writer.close();
                return hex(bytes.toByteArray());
            }
            case "bos.osw.array.lone": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                Writer writer = new OutputStreamWriter(bytes, cs(c));
                char[] units = {'x', (char) (0xd800 + c.length())};
                writer.write(new String(units, 1, 1));
                writer.close();
                return hex(bytes.toByteArray());
            }
            case "file.pw.printobj.lone": {
                Path path = path();
                PrintWriter writer = new PrintWriter(path.toFile(), cs(c));
                Object half = String.valueOf((char) (0xd800 + c.length()));
                writer.print(half);
                writer.close();
                return fileHex(path);
            }
            case "file.bw.valueof.lone": {
                Path path = path();
                Writer writer = Files.newBufferedWriter(path, cs(c));
                writer.write(String.valueOf((char) 0xd83d));
                writer.close();
                return fileHex(path);
            }
            case "lines.write.cs": {
                Path path = path();
                try {
                    Files.write(path, List.of(t, "x"), cs(c));
                } catch (Exception error) {
                    return exc(error) + " " + state(path);
                }
                return fileHex(path);
            }
            case "lines.write.set": {
                Path path = path();
                TreeSet<String> lines = new TreeSet<>();
                lines.add(t);
                lines.add("x");
                try {
                    Files.write(path, lines, cs(c));
                } catch (Exception error) {
                    return exc(error) + " " + state(path);
                }
                return fileHex(path);
            }
            case "lines.write.sb": {
                Path path = path();
                List<CharSequence> lines = List.of(new StringBuilder(t), "x");
                try {
                    Files.write(path, lines, cs(c));
                } catch (Exception error) {
                    return exc(error) + " " + state(path);
                }
                return fileHex(path);
            }
            case "rd.isr.fis": {
                Path path = path();
                Files.write(path, t.getBytes(cs(c)));
                try (BufferedReader reader = new BufferedReader(
                        new InputStreamReader(new FileInputStream(path.toFile()), cs(c)))) {
                    return readAll(reader);
                } catch (Exception error) {
                    return exc(error);
                }
            }
            case "rd.isr.name": {
                Path path = path();
                Files.write(path, t.getBytes(cs(c)));
                try (BufferedReader reader = new BufferedReader(
                        new InputStreamReader(new FileInputStream(path.toFile()), c))) {
                    return readAll(reader);
                } catch (Exception error) {
                    return exc(error);
                }
            }
            case "rd.filereader": {
                Path path = path();
                Files.write(path, t.getBytes(cs(c)));
                try (BufferedReader reader = new BufferedReader(new FileReader(path.toFile(), cs(c)))) {
                    return readAll(reader);
                } catch (Exception error) {
                    return exc(error);
                }
            }
            case "rd.lines.cs": {
                Path path = path();
                Files.write(path, t.getBytes(cs(c)));
                try (java.util.stream.Stream<String> lines = Files.lines(path, cs(c))) {
                    List<String> all = lines.collect(java.util.stream.Collectors.toList());
                    return all.size() + " " + units(String.join("|", all));
                } catch (Exception error) {
                    return exc(error);
                }
            }
            case "rd.readalllines.cs": {
                Path path = path();
                Files.write(path, t.getBytes(cs(c)));
                try {
                    List<String> all = Files.readAllLines(path, cs(c));
                    return all.size() + " " + units(String.join("|", all));
                } catch (Exception error) {
                    return exc(error);
                }
            }
            case "rd.readstring.cs": {
                Path path = path();
                Files.write(path, t.getBytes(cs(c)));
                try {
                    return units(Files.readString(path, cs(c)));
                } catch (Exception error) {
                    return exc(error);
                }
            }
            case "rd.newbr.cs": {
                Path path = path();
                Files.write(path, t.getBytes(cs(c)));
                try (BufferedReader reader = Files.newBufferedReader(path, cs(c))) {
                    return readAll(reader);
                } catch (Exception error) {
                    return exc(error);
                }
            }
            case "rd.raw.even":
                return readRaw(new byte[] {0x00, 0x61, 0x00, (byte) 0xe9, 0x4e, 0x2d}, c, false);
            case "rd.raw.odd":
                return readRaw(new byte[] {0x61, (byte) 0xe9, (byte) 0x80, 0x00, 0x41}, c, false);
            case "rd.raw.bebom":
                return readRaw(new byte[] {(byte) 0xfe, (byte) 0xff, 0x00, 0x61, 0x4e, 0x2d}, c, false);
            case "rd.raw.lebom":
                return readRaw(new byte[] {(byte) 0xff, (byte) 0xfe, 0x61, 0x00, 0x2d, 0x4e}, c, false);
            case "rd.raw.pair":
                return readRaw(new byte[] {(byte) 0xd8, 0x3d, (byte) 0xde, 0x00, 0x00, 0x41}, c, false);
            case "rd.raw.lonehigh":
                return readRaw(new byte[] {(byte) 0xd8, 0x3d, 0x00, 0x41}, c, false);
            case "rd.raw.even.fr":
                return readRaw(new byte[] {0x00, 0x61, 0x00, (byte) 0xe9, 0x4e, 0x2d}, c, true);
            case "rd.raw.empty":
                return readRaw(new byte[0], c, false);
            case "rd.raw.bomonly":
                return readRaw(new byte[] {(byte) 0xfe, (byte) 0xff}, c, false);
            case "lines.write.default": {
                Path path = path();
                Files.write(path, List.of(t, "x"));
                return fileHex(path);
            }
            case "lines.write.readback": {
                Path path = path();
                Path returned = Files.write(path, List.of(t, "x"));
                return returned.equals(path) + " " + Files.exists(path) + " "
                    + units(String.join("|", Files.readAllLines(path))) + " "
                    + units(Files.readString(path)) + " " + Files.readAllBytes(path).length;
            }
            case "lines.write.truncate": {
                Path path = path();
                Files.writeString(path, "0123456789abcd");
                Files.write(path, List.of("a"), cs(c));
                return fileHex(path);
            }
            case "lines.write.emptylist": {
                Path path = path();
                Files.writeString(path, "0123456789abcd");
                Files.write(path, List.<String>of(), cs(c));
                return Files.exists(path) + " " + Files.readAllBytes(path).length;
            }
            case "lines.write.emptyline": {
                Path path = path();
                Files.write(path, List.of(""), cs(c));
                return fileHex(path);
            }
            case "lines.write.append": {
                Path path = path();
                Files.write(path, List.of(t), cs(c), StandardOpenOption.APPEND, StandardOpenOption.CREATE);
                Files.write(path, List.of(t), cs(c), StandardOpenOption.APPEND, StandardOpenOption.CREATE);
                return fileHex(path);
            }
            case "lines.write.null": {
                Path path = path();
                try {
                    Files.write(path, Arrays.asList(t, null), cs(c));
                } catch (Exception error) {
                    return exc(error) + " " + state(path);
                }
                return fileHex(path);
            }
            case "lines.write.array": {
                Path path = path();
                String[] lines = {t, "x"};
                Files.write(path, Arrays.asList(lines), cs(c));
                return fileHex(path);
            }
            case "fos.bom.osw": {
                Path path = path();
                FileOutputStream o = new FileOutputStream(path.toFile());
                o.write(0xEF);
                o.write(0xBB);
                o.write(0xBF);
                Writer w = new OutputStreamWriter(o, cs(c));
                w.write(t);
                w.close();
                return fileHex(path);
            }
            case "nio.bom.osw": {
                Path path = path();
                OutputStream o = Files.newOutputStream(path);
                o.write(0xEF);
                o.write(0xBB);
                o.write(0xBF);
                Writer w = new OutputStreamWriter(o, cs(c));
                w.write(t);
                w.close();
                return fileHex(path);
            }
            case "fos.byte.osw": {
                Path path = path();
                FileOutputStream o = new FileOutputStream(path.toFile());
                o.write(65);
                Writer w = new OutputStreamWriter(o, cs(c));
                w.write(t);
                w.close();
                return fileHex(path);
            }
            case "fos.bytes.osw": {
                Path path = path();
                FileOutputStream o = new FileOutputStream(path.toFile());
                o.write(new byte[] {65, 66});
                Writer w = new OutputStreamWriter(o, cs(c));
                w.write(t);
                w.close();
                return fileHex(path);
            }
            case "fos.osw.then.byte": {
                Path path = path();
                FileOutputStream o = new FileOutputStream(path.toFile());
                Writer w = new OutputStreamWriter(o, cs(c));
                w.write(t);
                w.flush();
                o.write(65);
                w.close();
                return fileHex(path);
            }
            case "nio.osw.then.byte": {
                Path path = path();
                OutputStream o = Files.newOutputStream(path);
                Writer w = new OutputStreamWriter(o, cs(c));
                w.write(t);
                w.flush();
                o.write(65);
                w.close();
                return fileHex(path);
            }
            case "fos.pw.then.byte": {
                Path path = path();
                FileOutputStream o = new FileOutputStream(path.toFile());
                PrintWriter w = new PrintWriter(o);
                w.print(t);
                w.flush();
                o.write(65);
                w.print("b");
                w.close();
                return fileHex(path);
            }
            case "fos.pw.osw.then.byte": {
                Path path = path();
                FileOutputStream o = new FileOutputStream(path.toFile());
                PrintWriter w = new PrintWriter(new OutputStreamWriter(o, cs(c)));
                w.print(t);
                w.flush();
                o.write(65);
                w.print("b");
                w.close();
                return fileHex(path);
            }
            case "fos.osw.unflushed.bytes": {
                Path path = path();
                FileOutputStream o = new FileOutputStream(path.toFile());
                Writer w = new OutputStreamWriter(o, cs(c));
                w.write(t);
                o.write(65);
                o.write(66);
                w.flush();
                w.close();
                return fileHex(path);
            }
            case "fos.two.osw.bom": {
                Path path = path();
                FileOutputStream o = new FileOutputStream(path.toFile());
                Writer a = new OutputStreamWriter(o, cs(c));
                Writer b = new OutputStreamWriter(o, cs(c));
                a.write(t);
                a.flush();
                b.write(t);
                b.flush();
                String closing = close(a) + close(b);
                return fileHex(path) + closing;
            }
            case "fos.two.osw.order": {
                Path path = path();
                FileOutputStream o = new FileOutputStream(path.toFile());
                Writer a = new OutputStreamWriter(o, cs(c));
                Writer b = new OutputStreamWriter(o, cs(c));
                a.write("a");
                b.write("b");
                b.flush();
                a.flush();
                String closing = close(a) + close(b);
                return fileHex(path) + closing;
            }
            case "fos.two.osw.closeorder": {
                Path path = path();
                FileOutputStream o = new FileOutputStream(path.toFile());
                Writer a = new OutputStreamWriter(o, cs(c));
                Writer b = new OutputStreamWriter(o, cs(c));
                a.write("a");
                b.write("b");
                String closing = close(a) + close(b);
                return fileHex(path) + closing;
            }
            case "fos.two.ps": {
                Path path = path();
                FileOutputStream o = new FileOutputStream(path.toFile());
                PrintStream a = new PrintStream(o, true, cs(c));
                PrintStream b = new PrintStream(o, true, cs(c));
                a.print("a");
                b.print("b");
                a.print(t);
                a.close();
                b.close();
                return fileHex(path);
            }
            case "nio.two.osw": {
                Path path = path();
                OutputStream o = Files.newOutputStream(path);
                Writer a = new OutputStreamWriter(o, cs(c));
                a.write(t);
                a.flush();
                o.write(7);
                Writer b = new OutputStreamWriter(o, cs(c));
                b.write(t);
                b.flush();
                String closing = close(a) + close(b);
                return fileHex(path) + closing;
            }
            case "fos.two.pw": {
                Path path = path();
                FileOutputStream o = new FileOutputStream(path.toFile());
                PrintWriter a = new PrintWriter(o);
                PrintWriter b = new PrintWriter(o);
                a.print("a");
                b.print("b");
                b.flush();
                a.flush();
                a.close();
                b.close();
                return fileHex(path);
            }
            case "fos.ps.osw.mix": {
                Path path = path();
                FileOutputStream o = new FileOutputStream(path.toFile());
                PrintStream p = new PrintStream(o, true, StandardCharsets.UTF_8);
                Writer w = new OutputStreamWriter(o, StandardCharsets.UTF_8);
                w.write(t);
                p.print("x");
                w.flush();
                String closing = close(w) + close(p);
                return fileHex(path) + closing;
            }
            case "fos.osw.single": {
                Path path = path();
                FileOutputStream o = new FileOutputStream(path.toFile());
                Writer w = new OutputStreamWriter(o, cs(c));
                w.write(t);
                w.flush();
                w.write("z");
                w.close();
                return fileHex(path);
            }
            case "fos.raw.only": {
                Path path = path();
                FileOutputStream o = new FileOutputStream(path.toFile());
                o.write(65);
                o.write(new byte[] {66, 67});
                o.close();
                return fileHex(path);
            }
            case "del.fw.flush": {
                Path path = path();
                FileWriter w = new FileWriter(path.toFile(), cs(c));
                w.write(t);
                path.toFile().delete();
                w.flush();
                w.close();
                return path.toFile().exists() + " " + path.toFile().length();
            }
            case "del.fw.empty": {
                Path path = path();
                FileWriter w = new FileWriter(path.toFile(), cs(c));
                path.toFile().delete();
                w.close();
                return Boolean.toString(path.toFile().exists());
            }
            case "del.pw.nio": {
                Path path = path();
                PrintWriter w = new PrintWriter(path.toFile(), cs(c));
                w.print(t);
                Files.deleteIfExists(path);
                w.close();
                return Boolean.toString(path.toFile().exists());
            }
            case "del.fos": {
                Path path = path();
                FileOutputStream o = new FileOutputStream(path.toFile());
                o.write(65);
                path.toFile().delete();
                o.write(66);
                o.close();
                return path.toFile().exists() + " " + path.toFile().length();
            }
            case "move.fw": {
                Path path = path();
                Path moved = path();
                FileWriter w = new FileWriter(path.toFile(), cs(c));
                w.write(t);
                Files.move(path, moved);
                w.write("b");
                w.close();
                return "old=" + Files.exists(path) + " new=" + state(moved);
            }
            case "del.after.close": {
                Path path = path();
                FileWriter w = new FileWriter(path.toFile(), cs(c));
                w.write(t);
                w.close();
                boolean deleted = path.toFile().delete();
                return deleted + " " + path.toFile().exists();
            }
            case "del.bw.nio": {
                Path path = path();
                Writer w = Files.newBufferedWriter(path, cs(c));
                w.write(t);
                Files.delete(path);
                w.close();
                return Boolean.toString(Files.exists(path));
            }
            case "del.nio.is.open": {
                Path path = path();
                OutputStream o = Files.newOutputStream(path);
                o.write(65);
                Files.delete(path);
                o.write(66);
                o.close();
                return Boolean.toString(Files.exists(path));
            }
            case "open.fw.noparent.string":
                return open(() -> new FileWriter("u1-nodir-zz/x"));
            case "open.fw.noparent.file":
                return open(() -> new FileWriter(new File("u1-nodir-zz/x")));
            case "open.pw.noparent.string":
                return open(() -> new PrintWriter("u1-nodir-zz/x"));
            case "open.pw.noparent.file":
                return open(() -> new PrintWriter(new File("u1-nodir-zz/x")));
            case "open.fos.noparent.file":
                return open(() -> new FileOutputStream(new File("u1-nodir-zz/x")));
            case "open.fos.noparent.string":
                return open(() -> new FileOutputStream("u1-nodir-zz/x"));
            case "open.nio.bw.noparent":
                return open(() -> Files.newBufferedWriter(Path.of("u1-nodir-zz/x")));
            case "open.nio.ws.noparent":
                return open(() -> Files.writeString(Path.of("u1-nodir-zz/x"), t));
            case "open.nio.wbytes.noparent":
                return open(() -> Files.write(Path.of("u1-nodir-zz/x"), new byte[] {65}));
            case "open.nio.os.noparent":
                return open(() -> Files.newOutputStream(Path.of("u1-nodir-zz/x")));
            case "open.nio.wlines.noparent":
                return open(() -> Files.write(Path.of("u1-nodir-zz/x"), List.of(t)));
            case "open.fw.dir": {
                Path dir = path();
                Files.createDirectory(dir);
                return open(() -> new FileWriter(dir.toFile()));
            }
            case "open.pw.dir": {
                Path dir = path();
                Files.createDirectory(dir);
                return open(() -> new PrintWriter(dir.toFile()));
            }
            case "open.fos.dir": {
                Path dir = path();
                Files.createDirectory(dir);
                return open(() -> new FileOutputStream(dir.toFile()));
            }
            case "open.nio.bw.dir": {
                Path dir = path();
                Files.createDirectory(dir);
                return open(() -> Files.newBufferedWriter(dir));
            }
            case "open.fw.mkdirs.ok": {
                File dir = new File("u1-dd-" + c);
                dir.mkdirs();
                File file = new File(dir, "x");
                FileWriter w = new FileWriter(file);
                w.write(t);
                w.close();
                String result = hex(Files.readAllBytes(file.toPath()));
                file.delete();
                dir.delete();
                return result;
            }
            case "null.osw":
                return open(() -> new OutputStreamWriter((OutputStream) null));
            case "null.osw.cs":
                return open(() -> new OutputStreamWriter((OutputStream) null, cs(c)));
            case "null.pw.os":
                return open(() -> new PrintWriter((OutputStream) null));
            case "null.pw.writer":
                return open(() -> new PrintWriter((Writer) null));
            case "null.ps":
                return open(() -> new PrintStream((OutputStream) null));
            case "null.ps.cs":
                return open(() -> new PrintStream((OutputStream) null, true, cs(c)));
            case "null.fw.string":
                return open(() -> new FileWriter((String) null));
            case "null.fw.file":
                return open(() -> new FileWriter((File) null));
            case "null.pw.string":
                return open(() -> new PrintWriter((String) null));
            case "null.pw.file":
                return open(() -> new PrintWriter((File) null));
            case "null.fos.file":
                return open(() -> new FileOutputStream((File) null));
            case "null.bw":
                return open(() -> new BufferedWriter(null));
            case "null.bw.size":
                return open(() -> new BufferedWriter(null, 8));
            case "bw.size0":
                return open(() -> new BufferedWriter(new StringWriter(), 0));
            case "bw.sizeneg":
                return open(() -> new BufferedWriter(new StringWriter(), -1));
            case "br.size0":
                return open(() -> new BufferedReader(new StringReader("x"), 0));
            case "br.sizeneg":
                return open(() -> new BufferedReader(new StringReader("x"), -1));
            case "bw.size1": {
                StringWriter sw = new StringWriter();
                Writer w = new BufferedWriter(sw, 1);
                w.write(t);
                w.flush();
                return units(sw.toString());
            }
            case "br.size1": {
                BufferedReader r = new BufferedReader(new StringReader(t), 1);
                return readAll(r);
            }
            case "fw.two.trunc": {
                Path path = path();
                FileWriter a = new FileWriter(path.toFile(), cs(c));
                FileWriter b = new FileWriter(path.toFile(), cs(c));
                a.write("aa");
                b.write("b");
                a.close();
                b.close();
                return fileHex(path);
            }
            case "fw.two.offset": {
                Path path = path();
                FileWriter a = new FileWriter(path.toFile(), cs(c));
                a.write("abc");
                a.flush();
                FileWriter b = new FileWriter(path.toFile(), cs(c));
                b.write("d");
                b.flush();
                a.write("e");
                a.flush();
                a.close();
                b.close();
                return fileHex(path);
            }
            case "fw.two.pw": {
                Path path = path();
                PrintWriter a = new PrintWriter(path.toFile(), cs(c));
                PrintWriter b = new PrintWriter(path.toFile(), cs(c));
                a.print(t);
                b.print("b");
                a.close();
                b.close();
                return fileHex(path);
            }
            case "fw.one.ok": {
                Path path = path();
                FileWriter a = new FileWriter(path.toFile(), cs(c));
                a.write(t);
                a.close();
                FileWriter b = new FileWriter(path.toFile(), cs(c));
                b.write("b");
                b.close();
                return fileHex(path);
            }
            case "null.osw.name":
                return open(() -> new OutputStreamWriter((OutputStream) null, c));
            case "null.pw.os.flag":
                return open(() -> new PrintWriter((OutputStream) null, true));
            case "null.pw.writer.flag":
                return open(() -> new PrintWriter((Writer) null, true));
            case "null.ps.flag":
                return open(() -> new PrintStream((OutputStream) null, true));
            case "null.ps.name":
                return open(() -> new PrintStream((OutputStream) null, true, c));
            case "null.fw.string.append":
                return open(() -> new FileWriter((String) null, true));
            case "null.fos.string":
                return open(() -> new FileOutputStream((String) null));
            case "bw.null.size0":
                return open(() -> new BufferedWriter(null, 0));
            case "br.null.size0":
                return open(() -> new BufferedReader(null, 0));
            case "null.pw.string.cs":
                return open(() -> new PrintWriter((String) null, c));
            case "open.fw.abs.dir":
                return open("/tmp/u1-never", () -> new FileWriter("/tmp"));
            case "open.fos.abs.dir":
                return open("/tmp/u1-never", () -> new FileOutputStream("/tmp"));
            case "open.pw.abs.dir":
                return open("/tmp/u1-never", () -> new PrintWriter("/tmp"));
            case "open.fw.abs.noparent":
                return open("/nonexistent-dir-zz/x", () -> new FileWriter("/nonexistent-dir-zz/x"));
            case "open.fos.abs.noparent":
                return open("/nonexistent-dir-zz/x", () -> new FileOutputStream("/nonexistent-dir-zz/x"));
            case "open.fos.abs.noparent.file":
                return open("/nonexistent-dir-zz/x",
                    () -> new FileOutputStream(new File("/nonexistent-dir-zz/x")));
            case "open.pw.abs.noparent":
                return open("/nonexistent-dir-zz/x", () -> new PrintWriter("/nonexistent-dir-zz/x"));
            case "open.fw.fileparent": {
                Path file = path();
                Files.write(file, new byte[] {65});
                return open(file + "/x", () -> new FileWriter(file + "/x"));
            }
            case "open.fw.root":
                return open("/u1-never-root-file", () -> new FileWriter("/u1-never-root-file"));
            case "open.nio.ws.dir": {
                Path dir = path();
                Files.createDirectory(dir);
                return open(() -> Files.writeString(dir, t));
            }
            case "tmp.ws.ok": {
                Path path = Path.of("/tmp/u1-tmp-" + c + "-ws");
                Files.writeString(path, t, cs(c));
                return state(path) + deleted(path);
            }
            case "tmp.write.ok": {
                Path path = Path.of("/tmp/u1-tmp-" + c + "-w");
                Files.write(path, t.getBytes(cs(c)));
                return state(path) + deleted(path);
            }
            case "tmp.fw.ok": {
                Path path = Path.of("/tmp/u1-tmp-" + c + "-fw");
                FileWriter w = new FileWriter(path.toFile(), cs(c));
                w.write(t);
                w.close();
                return state(path) + deleted(path);
            }
            case "tmp.fos.ok": {
                Path path = Path.of("/tmp/u1-tmp-" + c + "-fos");
                FileOutputStream o = new FileOutputStream(path.toFile());
                o.write(65);
                o.close();
                return state(path) + deleted(path);
            }
            case "tmp.deep.noparent":
                return open("/tmp/u1-never-dir/x", () -> new FileWriter("/tmp/u1-never-dir/x"));
            default:
                return route3(route, c, t);
        }
    }

    /** The routes of the third review (`R3_ROUTES`, `LINE_ROUTES`, `CS_ROUTES`). */
    static String route3(String route, String c, String t) throws Exception {
        switch (route) {
            // Paths whose segments are not plain names.
            case "np.fw.dotdot":
                return open("u1-np.bin", () -> new FileWriter("u1-nodir-zz/../" + "u1-np.bin"));
            case "np.fw.dotdot.file":
                return open("u1-np.bin", () -> new FileWriter(new File("u1-nodir-zz/../" + "u1-np.bin")));
            case "np.pw.dotdot":
                return open("u1-np.bin", () -> new PrintWriter("u1-nodir-zz/../" + "u1-np.bin"));
            case "np.fos.dotdot":
                return open("u1-np.bin", () -> new FileOutputStream("u1-nodir-zz/../" + "u1-np.bin"));
            case "np.fos.dotdot.file":
                return open("u1-np.bin", () -> new FileOutputStream(new File("u1-nodir-zz/../" + "u1-np.bin")));
            case "np.nio.write.dotdot":
                return open("u1-np.bin", () -> Files.write(Path.of("u1-nodir-zz/../" + "u1-np.bin"), new byte[] {65}));
            case "np.nio.wlines.dotdot":
                return open("u1-np.bin", () -> Files.write(Path.of("u1-nodir-zz/../" + "u1-np.bin"), List.of(t)));
            case "np.nio.ws.dotdot":
                return open("u1-np.bin", () -> Files.writeString(Path.of("u1-nodir-zz/../" + "u1-np.bin"), t));
            case "np.nio.bw.dotdot":
                return open("u1-np.bin", () -> Files.newBufferedWriter(Path.of("u1-nodir-zz/../" + "u1-np.bin")));
            case "np.nio.os.dotdot":
                return open("u1-np.bin", () -> Files.newOutputStream(Path.of("u1-nodir-zz/../" + "u1-np.bin")));
            case "np.fw.dot":
                return open("u1-np.bin", () -> new FileWriter("./" + "u1-np.bin"));
            case "np.fw.dotsegment": {
                Path dir = path();
                Files.createDirectory(dir);
                String probed = dir + "/./x";
                String result = open(probed, () -> new FileWriter(probed));
                rm(dir.toString());
                return result;
            }
            case "np.fw.slashslash": {
                Path dir = path();
                Files.createDirectory(dir);
                String probed = dir + "//x";
                String result = open(probed, () -> new FileWriter(probed));
                rm(dir.toString() + "/x", dir.toString());
                return result;
            }
            case "np.fw.nul":
                return open("u1-np", () -> new FileWriter("u1-np\0x"));
            case "np.fw.absdotdot":
                return open("/tmp/u1-np", () -> new FileWriter("/tmp/u1-never-dir/../u1-np"));
            case "np.fw.missing.then.parent":
                return open("u1-np.bin", () -> new FileWriter("u1-np.bin" + "/../" + "u1-np.bin"));
            case "np.fw.p.dot":
                return open("u1-nodir-zz", () -> new FileWriter("u1-nodir-zz/."));
            case "np.fw.sibling":
                return open("u1-qq", () -> new FileWriter("u1-pp/../u1-qq"));
            case "np.reader.dotdot": {
                Path path = path();
                Files.write(path, t.getBytes(StandardCharsets.UTF_8));
                return attempt(() -> {
                    try (Reader reader = new FileReader("u1-nodir-zz/../" + path)) {
                        return readChars(reader);
                    }
                });
            }
            case "np.fis.dotdot": {
                Path path = path();
                Files.write(path, t.getBytes(StandardCharsets.UTF_8));
                return attempt(() -> {
                    try (InputStream in = new FileInputStream("u1-nodir-zz/../" + path)) {
                        return in.read();
                    }
                });
            }
            case "np.nio.readstring.dotdot": {
                Path path = path();
                Files.write(path, t.getBytes(StandardCharsets.UTF_8));
                return attempt(() -> Files.readString(Path.of("u1-nodir-zz/../" + path)));
            }
            case "np.nio.readbytes.dotdot": {
                Path path = path();
                Files.write(path, t.getBytes(StandardCharsets.UTF_8));
                return attempt(() -> Files.readAllBytes(Path.of("u1-nodir-zz/../" + path)));
            }
            case "np.nio.newbr.dotdot": {
                Path path = path();
                Files.write(path, t.getBytes(StandardCharsets.UTF_8));
                return attempt(() -> {
                    try (BufferedReader reader = Files.newBufferedReader(Path.of("u1-nodir-zz/../" + path))) {
                        return reader.readLine();
                    }
                });
            }
            case "np.cnf.dotdot":
                return attempt(() -> new File("u1-nodir-zz/../" + "u1-np.bin").createNewFile()) + " " + exists("u1-np.bin")
                    + deleted(Path.of("u1-np.bin"));
            case "np.cnf.missing":
                return attempt(() -> new File("u1-nodir-zz/x").createNewFile()) + " " + exists("u1-nodir-zz/x");
            case "np.cnf.new": {
                Path path = path();
                File file = path.toFile();
                return file.createNewFile() + " " + file.createNewFile() + " " + file.exists() + " " + file.length();
            }
            case "np.cnf.again": {
                Path path = path();
                Files.write(path, t.getBytes(StandardCharsets.UTF_8));
                return path.toFile().createNewFile() + " " + state(path);
            }
            case "np.cnf.dir": {
                Path dir = path();
                Files.createDirectory(dir);
                return dir.toFile().createNewFile() + " " + Files.isDirectory(dir);
            }
            case "np.mkdir.new": {
                Path dir = path();
                File file = dir.toFile();
                return file.mkdir() + " " + file.mkdir() + " " + file.isDirectory();
            }
            case "np.mkdir.again": {
                Path dir = path();
                Files.createDirectory(dir);
                return dir.toFile().mkdir() + " " + Files.isDirectory(dir);
            }
            case "np.mkdirs.again": {
                Path dir = path();
                Files.createDirectory(dir);
                return dir.toFile().mkdirs() + " " + Files.isDirectory(dir);
            }
            case "np.mkdirs.nested": {
                Path dir = path();
                File nested = new File(dir.toFile(), "a/b");
                String result = nested.mkdirs() + " " + nested.isDirectory();
                rm(dir + "/a/b", dir + "/a", dir.toString());
                return result;
            }
            case "np.mkdir.missingparent": {
                boolean made = new File("u1-nodir-zz/a").mkdir();
                return made + " " + exists("u1-nodir-zz/a");
            }
            case "np.mkdir.dot":
                return Boolean.toString(new File(".").mkdir());
            case "np.mkdirs.dot":
                return Boolean.toString(new File(".").mkdirs());
            case "np.mkdir.dotdot":
                return new File("..").mkdir() + " " + new File("..").mkdirs();
            case "np.mkdir.root":
                return Boolean.toString(new File("/").mkdir());
            case "np.mkdirs.root":
                return Boolean.toString(new File("/").mkdirs());
            case "np.mkdir.file": {
                Path path = path();
                Files.write(path, new byte[] {65});
                return path.toFile().mkdir() + " " + Files.isRegularFile(path);
            }
            case "np.mkdirs.file": {
                Path path = path();
                Files.write(path, new byte[] {65});
                return path.toFile().mkdirs() + " " + Files.isRegularFile(path);
            }
            case "np.mkdir.dotdotdir": {
                String dir = "u1-md";
                boolean made = new File("u1-nodir-zz/../" + dir).mkdir();
                String result = made + " " + exists(dir);
                rm(dir);
                return result;
            }
            case "np.cnf.dotdot.exists": {
                Path path = path();
                Files.write(path, new byte[] {65});
                return attempt(() -> new File("u1-nodir-zz/../" + path).createNewFile());
            }
            case "np.cnf.nul":
                return attempt(() -> new File("u1-np\0x").createNewFile());

            // A file a writer has open, touched by another call.
            case "fo.fw.ws": {
                Path path = path();
                FileWriter w = new FileWriter(path.toFile(), cs(c));
                String a = attempt(() -> Files.writeString(path, "zzzz"));
                w.write(t);
                w.flush();
                w.close();
                return a + " " + state(path);
            }
            case "fo.fw.wbytes": {
                Path path = path();
                FileWriter w = new FileWriter(path.toFile(), cs(c));
                String a = attempt(() -> Files.write(path, new byte[] {1, 2, 3, 4, 5, 6, 7, 8}));
                w.write(t);
                w.close();
                return a + " " + state(path);
            }
            case "fo.fw.wlines": {
                Path path = path();
                FileWriter w = new FileWriter(path.toFile(), cs(c));
                String a = attempt(() -> Files.write(path, List.of("zz")));
                w.write(t);
                w.close();
                return a + " " + state(path);
            }
            case "fo.fw.readbytes": {
                Path path = path();
                FileWriter w = new FileWriter(path.toFile(), cs(c));
                w.write(t);
                w.flush();
                String a = attempt(() -> Files.readAllBytes(path));
                w.close();
                return a + " " + state(path);
            }
            case "fo.fw.readstring": {
                Path path = path();
                FileWriter w = new FileWriter(path.toFile(), cs(c));
                w.write(t);
                w.flush();
                String a = attempt(() -> Files.readString(path));
                w.close();
                return a + " " + state(path);
            }
            case "fo.fw.reader": {
                Path path = path();
                FileWriter w = new FileWriter(path.toFile(), cs(c));
                w.write(t);
                w.flush();
                String a = attempt(() -> {
                    try (Reader reader = new FileReader(path.toFile(), cs(c))) {
                        return readChars(reader);
                    }
                });
                w.close();
                return a + " " + state(path);
            }
            case "fo.fw.copy": {
                Path path = path();
                Path copy = path();
                FileWriter w = new FileWriter(path.toFile(), cs(c));
                w.write(t);
                w.flush();
                String a = attempt(() -> Files.copy(path, copy));
                w.write("b");
                w.close();
                return a + " " + state(path) + " " + state(copy);
            }
            case "fo.fw.exists": {
                Path path = path();
                FileWriter w = new FileWriter(path.toFile(), cs(c));
                String a = Files.exists(path) + " " + path.toFile().exists() + " " + Files.isRegularFile(path);
                w.write(t);
                w.close();
                return a + " " + state(path);
            }
            case "fo.fos.ws": {
                Path path = path();
                FileOutputStream o = new FileOutputStream(path.toFile());
                o.write(65);
                String a = attempt(() -> Files.writeString(path, "zzzz"));
                o.write(66);
                o.close();
                return a + " " + state(path);
            }
            case "fo.fos.wbytes": {
                Path path = path();
                FileOutputStream o = new FileOutputStream(path.toFile());
                o.write(65);
                String a = attempt(() -> Files.write(path, new byte[] {1, 2, 3, 4}));
                o.write(66);
                o.close();
                return a + " " + state(path);
            }
            case "fo.fos.reader": {
                Path path = path();
                FileOutputStream o = new FileOutputStream(path.toFile());
                o.write(65);
                String a = attempt(() -> {
                    try (InputStream in = new FileInputStream(path.toFile())) {
                        return in.read();
                    }
                });
                o.close();
                return a + " " + state(path);
            }
            case "fo.pw.ws": {
                Path path = path();
                PrintWriter pw = new PrintWriter(path.toFile(), cs(c));
                pw.print(t);
                pw.flush();
                String a = attempt(() -> Files.writeString(path, "zzzz"));
                pw.print("b");
                pw.close();
                return a + " " + state(path);
            }
            case "fo.bw.ws": {
                Path path = path();
                BufferedWriter bw = Files.newBufferedWriter(path, cs(c));
                bw.write(t);
                bw.flush();
                String a = attempt(() -> Files.writeString(path, "zzzz"));
                bw.write("b");
                bw.close();
                return a + " " + state(path);
            }
            case "fo.fw.fw": {
                Path path = path();
                FileWriter a = new FileWriter(path.toFile(), cs(c));
                a.write(t);
                a.flush();
                FileWriter b = new FileWriter(path.toFile(), cs(c));
                b.write("b");
                b.close();
                a.write("e");
                a.close();
                return state(path);
            }
            case "fo.fw.then.closed": {
                Path path = path();
                FileWriter w = new FileWriter(path.toFile(), cs(c));
                w.write(t);
                w.close();
                Files.writeString(path, "zzzz");
                String a = state(path);
                String b = hex(Files.readAllBytes(path));
                return a + " " + b;
            }
            case "fo.fw.ws.read.after": {
                Path path = path();
                FileWriter w = new FileWriter(path.toFile(), cs(c));
                w.write(t);
                w.flush();
                String a = attempt(() -> Files.writeString(path, "zz", StandardOpenOption.APPEND));
                w.write("b");
                w.close();
                String b = attempt(() -> Files.readAllBytes(path));
                return a + " " + b;
            }
            case "fo.fw.append.ws": {
                Path path = path();
                FileWriter w = new FileWriter(path.toFile(), cs(c), true);
                w.write(t);
                w.flush();
                String a = attempt(() -> Files.writeString(path, "zz", StandardOpenOption.APPEND));
                w.write("b");
                w.close();
                return a + " " + state(path);
            }
            case "fo.nio.os.ws": {
                Path path = path();
                OutputStream o = Files.newOutputStream(path);
                o.write(65);
                String a = attempt(() -> Files.writeString(path, "zzzz"));
                o.write(66);
                o.close();
                return a + " " + state(path);
            }
            case "fo.fw.truncate": {
                Path path = path();
                FileWriter w = new FileWriter(path.toFile(), cs(c));
                w.write(t);
                w.flush();
                String a = attempt(() -> {
                    new FileOutputStream(path.toFile()).close();
                    return 0;
                });
                w.write("b");
                w.close();
                return a + " " + state(path);
            }
            case "fo.fw.delete": {
                Path path = path();
                FileWriter w = new FileWriter(path.toFile(), cs(c));
                w.write(t);
                w.flush();
                boolean gone = path.toFile().delete();
                w.write("b");
                w.close();
                return gone + " " + exists(path.toString());
            }
            case "fo.fw.move": {
                Path path = path();
                Path other = path();
                FileWriter w = new FileWriter(path.toFile(), cs(c));
                w.write(t);
                w.flush();
                String a = attempt(() -> Files.move(path, other));
                w.write("b");
                w.close();
                return a + " " + exists(path.toString()) + " " + exists(other.toString());
            }
            case "fo.fw.size": {
                Path path = path();
                FileWriter w = new FileWriter(path.toFile(), cs(c));
                w.write(t);
                w.flush();
                String a = attempt(() -> Files.size(path));
                w.close();
                return a;
            }
            case "fo.fw.length": {
                Path path = path();
                FileWriter w = new FileWriter(path.toFile(), cs(c));
                w.write(t);
                w.flush();
                String a = Long.toString(path.toFile().length());
                w.close();
                return a;
            }

            // Reader constructors and reads after close.
            case "rdc.isr.bais.nope":
                return attempt(() -> new InputStreamReader(new ByteArrayInputStream(new byte[] {65}), "nope"));
            case "rdc.isr.bais.nullcs":
                return attempt(() -> new InputStreamReader(new ByteArrayInputStream(new byte[] {65}), (Charset) null));
            case "rdc.isr.bais.nullname":
                return attempt(() -> new InputStreamReader(new ByteArrayInputStream(new byte[] {65}), (String) null));
            case "rdc.isr.fis.nope": {
                Path path = path();
                Files.write(path, new byte[] {65});
                return attempt(() -> new InputStreamReader(new FileInputStream(path.toFile()), "nope"));
            }
            case "rdc.isr.fis.nullcs": {
                Path path = path();
                Files.write(path, new byte[] {65});
                return attempt(() -> new InputStreamReader(new FileInputStream(path.toFile()), (Charset) null));
            }
            case "rdc.isr.fis.nullname": {
                Path path = path();
                Files.write(path, new byte[] {65});
                return attempt(() -> new InputStreamReader(new FileInputStream(path.toFile()), (String) null));
            }
            case "rdc.fr.nullstring":
                return attempt(() -> new FileReader((String) null));
            case "rdc.fr.nullfile":
                return attempt(() -> new FileReader((File) null));
            case "rdc.fis.nullstring":
                return attempt(() -> new FileInputStream((String) null));
            case "rdc.fis.nullfile":
                return attempt(() -> new FileInputStream((File) null));
            case "rdc.fr.nope": {
                Path path = path();
                Files.write(path, new byte[] {65});
                return attempt(() -> new FileReader(path.toFile(), Charset.forName("nope")));
            }
            case "rdc.fr.nullcs": {
                Path path = path();
                Files.write(path, new byte[] {65});
                return attempt(() -> new FileReader(path.toFile(), (Charset) null));
            }
            case "rdc.br.afterclose": {
                Path path = path();
                Files.write(path, t.getBytes(StandardCharsets.UTF_8));
                BufferedReader br = new BufferedReader(new FileReader(path.toFile()));
                br.close();
                return attempt(() -> br.readLine());
            }
            case "rdc.fr.afterclose": {
                Path path = path();
                Files.write(path, t.getBytes(StandardCharsets.UTF_8));
                FileReader fr = new FileReader(path.toFile());
                fr.close();
                return attempt(() -> fr.read());
            }
            case "rdc.isr.afterclose": {
                Path path = path();
                Files.write(path, t.getBytes(StandardCharsets.UTF_8));
                InputStreamReader isr = new InputStreamReader(new FileInputStream(path.toFile()), StandardCharsets.UTF_8);
                isr.close();
                return attempt(() -> isr.read());
            }
            case "rdc.br.doubleclose": {
                Path path = path();
                Files.write(path, t.getBytes(StandardCharsets.UTF_8));
                BufferedReader br = new BufferedReader(new FileReader(path.toFile()));
                br.close();
                return attempt(() -> {
                    br.close();
                    return 1;
                });
            }
            case "rdc.fis.dir": {
                Path dir = path();
                Files.createDirectory(dir);
                return attempt(() -> new FileInputStream(dir.toFile()));
            }
            case "rdc.fr.dir": {
                Path dir = path();
                Files.createDirectory(dir);
                return attempt(() -> new FileReader(dir.toFile()));
            }
            case "rdc.readstring.dir": {
                Path dir = path();
                Files.createDirectory(dir);
                return attempt(() -> Files.readString(dir));
            }
            case "rdc.readbytes.dir": {
                Path dir = path();
                Files.createDirectory(dir);
                return attempt(() -> Files.readAllBytes(dir));
            }
            case "rdc.newbr.dir": {
                Path dir = path();
                Files.createDirectory(dir);
                return attempt(() -> {
                    try (BufferedReader reader = Files.newBufferedReader(dir)) {
                        return reader.readLine();
                    }
                });
            }
            case "rdc.fis.missing":
                return attempt(() -> new FileInputStream("u1-nope-zz"));
            case "rdc.fr.missing":
                return attempt(() -> new FileReader("u1-nope-zz"));
            case "rdc.readstring.missing":
                return attempt(() -> Files.readString(Path.of("u1-nope-zz")));

            // Raw reads of a stream a reader is built over, and a file that changed under a reader.
            case "mix.isr.fis": {
                Path path = path();
                Files.write(path, "abcdef".getBytes(StandardCharsets.US_ASCII));
                FileInputStream in = new FileInputStream(path.toFile());
                InputStreamReader r = new InputStreamReader(in, StandardCharsets.UTF_8);
                int a = r.read();
                int b = in.read();
                r.close();
                return a + " " + b;
            }
            case "mix.isr.avail": {
                Path path = path();
                Files.write(path, "abcdef".getBytes(StandardCharsets.US_ASCII));
                FileInputStream in = new FileInputStream(path.toFile());
                InputStreamReader r = new InputStreamReader(in, StandardCharsets.UTF_8);
                int a = r.read();
                int b = in.available();
                r.close();
                return a + " " + b;
            }
            case "mix.bis": {
                Path path = path();
                Files.write(path, "abcdef".getBytes(StandardCharsets.US_ASCII));
                FileInputStream in = new FileInputStream(path.toFile());
                BufferedInputStream b = new BufferedInputStream(in);
                int x = b.read();
                int y = in.read();
                int z = b.available();
                b.close();
                return x + " " + y + " " + z;
            }
            case "mix.bis.avail": {
                Path path = path();
                Files.write(path, "abcdef".getBytes(StandardCharsets.US_ASCII));
                BufferedInputStream b = new BufferedInputStream(new FileInputStream(path.toFile()));
                int x = b.read();
                int z = b.available();
                b.close();
                return x + " " + z;
            }
            case "mix.fr.rewrite": {
                Path path = path();
                Files.write(path, "abcdef".getBytes(StandardCharsets.US_ASCII));
                FileReader in = new FileReader(path.toFile());
                Files.writeString(path, "XYZ");
                String a = readChars(in);
                in.close();
                return a;
            }
            case "mix.fis.rewrite": {
                Path path = path();
                Files.write(path, "abcdef".getBytes(StandardCharsets.US_ASCII));
                FileInputStream in = new FileInputStream(path.toFile());
                Files.writeString(path, "XYZ");
                int a = in.read();
                in.close();
                return Integer.toString(a);
            }
            case "mix.isr.only": {
                Path path = path();
                Files.write(path, "abcdef".getBytes(StandardCharsets.US_ASCII));
                InputStreamReader r = new InputStreamReader(new FileInputStream(path.toFile()), StandardCharsets.UTF_8);
                String a = readChars(r);
                r.close();
                return a;
            }
            case "mix.bis.only": {
                Path path = path();
                Files.write(path, "abcdef".getBytes(StandardCharsets.US_ASCII));
                BufferedInputStream b = new BufferedInputStream(new FileInputStream(path.toFile()));
                StringBuilder out2 = new StringBuilder();
                int next;
                while ((next = b.read()) >= 0) {
                    out2.append(next).append(' ');
                }
                b.close();
                return out2.toString().trim();
            }
            case "mix.fr.append": {
                Path path = path();
                Files.write(path, "abcdef".getBytes(StandardCharsets.US_ASCII));
                FileReader in = new FileReader(path.toFile());
                Files.writeString(path, "XYZ", StandardOpenOption.APPEND);
                String a = readChars(in);
                in.close();
                return a;
            }
            case "mix.br.rewrite": {
                Path path = path();
                Files.write(path, "abc\ndef".getBytes(StandardCharsets.US_ASCII));
                BufferedReader in = new BufferedReader(new FileReader(path.toFile()));
                Files.writeString(path, "XYZ\nW");
                String a = lineList(in);
                in.close();
                return a;
            }

            // A writer over a PrintStream.
            case "pso.osw.file": {
                Path path = path();
                PrintStream p = new PrintStream(new FileOutputStream(path.toFile()), true, "UTF-8");
                p.print("e");
                Writer w = new OutputStreamWriter(p, cs(c));
                w.write(t);
                p.print("y");
                w.close();
                return state(path);
            }
            case "pso.osw.bos": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                PrintStream p = new PrintStream(bytes, true, "UTF-8");
                p.print("e");
                Writer w = new OutputStreamWriter(p, cs(c));
                w.write(t);
                p.print("y");
                w.close();
                return hex(bytes.toByteArray());
            }
            case "pso.pw.file": {
                Path path = path();
                PrintStream p = new PrintStream(new FileOutputStream(path.toFile()), true, "UTF-8");
                PrintWriter pw = new PrintWriter(p);
                pw.print(t);
                p.print("y");
                pw.close();
                return state(path);
            }
            case "pso.pw.bos": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                PrintStream p = new PrintStream(bytes, true, "UTF-8");
                PrintWriter pw = new PrintWriter(p);
                pw.print(t);
                p.print("y");
                pw.close();
                return hex(bytes.toByteArray());
            }
            case "pso.ps.file": {
                Path path = path();
                PrintStream p = new PrintStream(new FileOutputStream(path.toFile()), true, "UTF-8");
                p.print("e");
                PrintStream q = new PrintStream(p, true, "UTF-8");
                q.print(t);
                p.print("y");
                q.close();
                return state(path);
            }
            case "pso.osw.only": {
                Path path = path();
                PrintStream p = new PrintStream(new FileOutputStream(path.toFile()), true, "UTF-8");
                Writer w = new OutputStreamWriter(p, cs(c));
                w.write(t);
                w.close();
                return state(path);
            }

            // Truncated and malformed UTF-8.
            case "sc.dotdot": {
                Path path = path();
                Files.write(path, "a b".getBytes(StandardCharsets.UTF_8));
                return attempt(() -> new Scanner(new File("u1-nodir-zz/../" + path)).next());
            }
            case "sc.dir": {
                Path dir = path();
                Files.createDirectory(dir);
                return attempt(() -> new Scanner(dir.toFile()));
            }
            case "sc.open": {
                Path path = path();
                FileWriter w = new FileWriter(path.toFile(), cs(c));
                w.write("a b");
                w.flush();
                String a = attempt(() -> new Scanner(path.toFile()).next());
                w.close();
                return a;
            }
            case "sc.rewrite": {
                Path path = path();
                Files.write(path, "abc def".getBytes(StandardCharsets.UTF_8));
                Scanner scanner = new Scanner(path.toFile());
                Files.writeString(path, "XYZ UVW");
                String a = attempt(() -> scanner.next());
                scanner.close();
                return a;
            }
            case "sc.ok": {
                Path path = path();
                Files.write(path, "abc def".getBytes(StandardCharsets.UTF_8));
                Scanner scanner = new Scanner(path.toFile());
                String a = scanner.next() + " " + scanner.next() + " " + scanner.hasNext();
                scanner.close();
                return a;
            }
            case "sc.missing":
                return attempt(() -> new Scanner(new File("u1-nope-zz")));
            case "rdc.inner.closed": {
                Path path = path();
                Files.write(path, "ab\ncd".getBytes(StandardCharsets.UTF_8));
                FileReader fr = new FileReader(path.toFile());
                BufferedReader br = new BufferedReader(fr);
                fr.close();
                return attempt(() -> br.readLine());
            }
            case "rdc.isr.innerclose": {
                Path path = path();
                Files.write(path, "ab".getBytes(StandardCharsets.UTF_8));
                FileInputStream in = new FileInputStream(path.toFile());
                InputStreamReader isr = new InputStreamReader(in, StandardCharsets.UTF_8);
                in.close();
                return attempt(() -> isr.read());
            }
            case "rdc.outer.close.inner": {
                Path path = path();
                Files.write(path, "ab".getBytes(StandardCharsets.UTF_8));
                FileReader fr = new FileReader(path.toFile());
                BufferedReader br = new BufferedReader(fr);
                br.close();
                return attempt(() -> fr.read());
            }
            case "fo.fw.copy.over": {
                Path path = path();
                Path source = path();
                Files.write(source, new byte[] {1, 2, 3});
                FileWriter w = new FileWriter(path.toFile(), cs(c));
                w.write(t);
                w.flush();
                String a = attempt(() -> Files.copy(source, path, java.nio.file.StandardCopyOption.REPLACE_EXISTING));
                w.write("b");
                w.close();
                return a + " " + state(path);
            }
            case "fo.fw.copy.stream": {
                Path path = path();
                FileWriter w = new FileWriter(path.toFile(), cs(c));
                w.write(t);
                w.flush();
                String a = attempt(() -> Files.copy(new ByteArrayInputStream(new byte[] {1, 2, 3}), path,
                    java.nio.file.StandardCopyOption.REPLACE_EXISTING));
                w.write("b");
                w.close();
                return a + " " + state(path);
            }
            case "u8.trunc2":
                return readRaw(new byte[] {(byte) 0xe2, (byte) 0x82}, "UTF-8", true) + " / "
                    + readRaw(new byte[] {(byte) 0xe2, (byte) 0x82}, "UTF-8", false);
            case "u8.trunc2.lead":
                return readRaw(new byte[] {0x41, (byte) 0xe2, (byte) 0x82}, "UTF-8", true) + " / "
                    + readRaw(new byte[] {0x41, (byte) 0xe2, (byte) 0x82}, "UTF-8", false);
            case "u8.trunc2.tail":
                return readRaw(new byte[] {(byte) 0xe2, (byte) 0x82, 0x41}, "UTF-8", true) + " / "
                    + readRaw(new byte[] {(byte) 0xe2, (byte) 0x82, 0x41}, "UTF-8", false);
            case "u8.trunc3":
                return readRaw(new byte[] {(byte) 0xf0, (byte) 0x90, (byte) 0x80}, "UTF-8", true) + " / "
                    + readRaw(new byte[] {(byte) 0xf0, (byte) 0x90, (byte) 0x80}, "UTF-8", false);
            case "u8.f4bad":
                return readRaw(new byte[] {(byte) 0xf4, (byte) 0x90, (byte) 0x80, (byte) 0x80}, "UTF-8", true) + " / "
                    + readRaw(new byte[] {(byte) 0xf4, (byte) 0x90, (byte) 0x80, (byte) 0x80}, "UTF-8", false);
            case "u8.trunc.e0":
                return readRaw(new byte[] {(byte) 0xe0, (byte) 0xa0}, "UTF-8", true) + " / "
                    + readRaw(new byte[] {(byte) 0xe0, (byte) 0xa0}, "UTF-8", false);
            case "u8.trunc.single":
                return readRaw(new byte[] {(byte) 0xe2}, "UTF-8", true) + " / "
                    + readRaw(new byte[] {(byte) 0xe2}, "UTF-8", false);
            case "u8.trunc.f0":
                return readRaw(new byte[] {(byte) 0xf0, (byte) 0x90}, "UTF-8", true) + " / "
                    + readRaw(new byte[] {(byte) 0xf0, (byte) 0x90}, "UTF-8", false);
            case "u8.ok":
                return readRaw(t.getBytes(StandardCharsets.UTF_8), "UTF-8", true) + " / "
                    + readRaw(t.getBytes(StandardCharsets.UTF_8), "UTF-8", false);
            case "u8.t.0": return truncShape(new int[] {0xc3});
            case "u8.t.1": return truncShape(new int[] {0x41, 0xc3});
            case "u8.t.2": return truncShape(new int[] {0xe1, 0x80});
            case "u8.t.3": return truncShape(new int[] {0xe1, 0x80, 0x41});
            case "u8.t.4": return truncShape(new int[] {0xed, 0x9f});
            case "u8.t.5": return truncShape(new int[] {0xf0, 0x9f});
            case "u8.t.6": return truncShape(new int[] {0xf0, 0x9f, 0x98});
            case "u8.t.7": return truncShape(new int[] {0xf4, 0x8f, 0xbf});
            case "u8.t.8": return truncShape(new int[] {0xf1, 0x80, 0x80});
            case "u8.t.9": return truncShape(new int[] {0xe0, 0xa0, 0x80, 0xc3});
            case "ps.mkdir.again":
                return "unused";
            case "prop.fileencoding":
                return String.valueOf(System.getProperty("file.encoding"));
            case "prop.nativeencoding":
                return String.valueOf(System.getProperty("native.encoding"));
            case "prop.stdoutencoding":
                return String.valueOf(System.getProperty("stdout.encoding"));
            default:
                break;
        }
        if (route.startsWith("r5.")) {
            return r5(route);
        }
        if (route.startsWith("r6.")) {
            return r6(route.substring("r6.".length()));
        }
        if (route.startsWith("r7.")) {
            return r7(route.substring("r7.".length()));
        }
        if (route.startsWith("u8.mal.")) {
            String[] part = route.split("\\.");
            byte[] bytes = malformed(part[3]);
            Path path = path();
            Files.write(path, bytes);
            switch (part[2]) {
                case "readstring":
                    return attempt(() -> Files.readString(path));
                case "readalllines":
                    return attempt(() -> Files.readAllLines(path));
                case "lines":
                    return attempt(() -> {
                        try (java.util.stream.Stream<String> lines = Files.lines(path)) {
                            return lines.collect(java.util.stream.Collectors.toList());
                        }
                    });
                case "newbr":
                    return attempt(() -> {
                        try (BufferedReader reader = Files.newBufferedReader(path)) {
                            return reader.readLine();
                        }
                    });
                case "fr":
                    return readRaw(bytes, "UTF-8", true);
                default:
                    return readRaw(bytes, "UTF-8", false);
            }
        }
        if (route.startsWith("rl.")) {
            Path path = path();
            String text = t;
            Files.write(path, text.getBytes(cs(c)));
            switch (route) {
                case "rl.fr":
                    try (BufferedReader reader = new BufferedReader(new FileReader(path.toFile(), cs(c)))) {
                        return lineList(reader);
                    }
                case "rl.nbr":
                    try (BufferedReader reader = Files.newBufferedReader(path, cs(c))) {
                        return lineList(reader);
                    }
                case "rl.isr":
                    try (BufferedReader reader = new BufferedReader(
                            new InputStreamReader(new FileInputStream(path.toFile()), cs(c)))) {
                        return lineList(reader);
                    }
                case "rl.lines":
                    try (java.util.stream.Stream<String> lines = Files.lines(path, cs(c))) {
                        List<String> all = lines.collect(java.util.stream.Collectors.toList());
                        return all.size() + ": " + units(String.join("|", all));
                    }
                default:
                    List<String> all = Files.readAllLines(path, cs(c));
                    return all.size() + ": " + units(String.join("|", all));
            }
        }
        if (route.startsWith("cs.")) {
            String name = c;
            switch (route) {
                case "cs.forname":
                    return attempt(() -> Charset.forName(name).name());
                case "cs.issupported":
                    return attempt(() -> Charset.isSupported(name));
                case "cs.string.name":
                    return attempt(() -> new String(new byte[] {104, 105, (byte) 0xe9}, name));
                case "cs.getbytes.name":
                    return attempt(() -> "hié".getBytes(name));
                case "cs.osw.name": {
                    ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                    return attempt(() -> {
                        Writer w = new OutputStreamWriter(bytes, name);
                        w.write("hié");
                        w.close();
                        return bytes.toByteArray();
                    });
                }
                case "cs.isr.name":
                    return attempt(() -> {
                        Reader r = new InputStreamReader(new ByteArrayInputStream(new byte[] {104, 105}), name);
                        return readChars(r);
                    });
                case "cs.fw.name": {
                    Path path = path();
                    return attempt(() -> {
                        PrintStream ps = new PrintStream(new FileOutputStream(path.toFile()), true, name);
                        ps.print("hié");
                        ps.close();
                        return Files.readAllBytes(path);
                    });
                }
                default:
                    return attempt(() -> {
                        PrintStream ps = new PrintStream(new ByteArrayOutputStream(), true, name);
                        ps.close();
                        return 1;
                    });
            }
        }
        return route4(route, c, t);
    }

    // ---- The fourth review (`R4_ROUTES`). ----

    static final Path R4 = Path.of("u1-r4");

    interface R4Row {
        String run(Path dir) throws Exception;
    }

    static void rmtree(Path path) {
        try {
            if (Files.isDirectory(path, java.nio.file.LinkOption.NOFOLLOW_LINKS)) {
                try (java.nio.file.DirectoryStream<Path> kids = Files.newDirectoryStream(path)) {
                    for (Path kid : kids) {
                        rmtree(kid);
                    }
                }
            }
            Files.deleteIfExists(path);
        } catch (IOException error) {
            // the row's tree says what is left
        }
    }

    /**
     * Every name a file system row can leave behind, parents before children. The state is read
     * name by name (no directory listing: the runtime counts one), and so is the cleanup.
     */
    static final String[] R4_NAMES = {
        "a", "a/b", "a/b/c", "cp", "cp/f", "ed", "ed/x", "ef", "ef/x", "ef/y", "ef/y/z", "fresh", "mv",
        "mv/f", "nd", "nd/f", "nd/mv", "none", "none/x", "missing", "missing/x", "x", "x/f",
    };

    static String tree(Path dir) throws IOException {
        if (!Files.exists(dir)) {
            return "[gone]";
        }
        StringBuilder out = new StringBuilder();
        for (String name : R4_NAMES) {
            Path kid = dir.resolve(name);
            if (Files.isDirectory(kid)) {
                out.append("[").append(name).append("/]");
            } else if (Files.exists(kid)) {
                out.append("[").append(name).append("=").append(hex(Files.readAllBytes(kid))).append("]");
            }
        }
        return out.toString();
    }

    /** Removes what a row left, children first, then the directory; a leftover is walked and removed. */
    static void r4clean(Path dir) throws IOException {
        for (int i = R4_NAMES.length - 1; i >= 0; i--) {
            Path kid = dir.resolve(R4_NAMES[i]);
            if (Files.exists(kid)) {
                Files.deleteIfExists(kid);
            }
        }
        if (Files.exists(dir)) {
            try {
                Files.delete(dir);
            } catch (IOException error) {
                rmtree(dir);
            }
        }
    }

    /** The directory every file system row starts from: file `ef`, empty directory `ed`, `nd/f`. */
    static Path r4base() throws IOException {
        if (Files.exists(R4)) {
            r4clean(R4);
        }
        Files.createDirectory(R4);
        Files.write(R4.resolve("ef"), new byte[] {0x45, 0x46});
        Files.createDirectory(R4.resolve("ed"));
        Files.createDirectory(R4.resolve("nd"));
        Files.write(R4.resolve("nd").resolve("f"), new byte[] {0x4e});
        return R4;
    }

    /** Rows that print the exception's message whatever the class: the system's own text, too. */
    static final String R4_FULL =
        ",r4.copy.exists,r4.move.missing,r4.copy.missing,r4.fnf.fis,r4.fnf.fr,r4.fnf.fis.file,"
        + "r4.fnf.under.fis,r4.fnf.under.fr,r4.nio.newbr.missing,r4.nio.newis.missing,"
        + "r4.nio.ws.write.missing,";

    /** What `attempt` says of an exception: the message only where the JDK wrote it. */
    static String caught(Throwable error) {
        if (error instanceof java.nio.file.NoSuchFileException) {
            return exc(error);
        }
        if (error instanceof java.io.FileNotFoundException || error instanceof java.nio.file.FileSystemException
            || error instanceof java.nio.file.InvalidPathException) {
            return excClass(error);
        }
        String message = error.getMessage();
        boolean jdkText = !error.getClass().equals(IOException.class) || message == null
            || message.equals("Stream closed") || message.equals("Stream Closed")
            || message.equals("Invalid file path");
        return jdkText ? exc(error) : excClass(error);
    }

    /**
     * One row over the base directory: what the operation says (its exception, or `ok`), then the
     * names it left. No lambda: the runtime walks every frame of a counted call, and a row nested
     * ten deep is refused by its own stack bound.
     */
    static String r4fs(String route) throws Exception {
        Path dir = r4base();
        try {
            String said;
            try {
                said = r4op(route, dir);
            } catch (Throwable error) {
                said = R4_FULL.contains("," + route + ",") ? exc(error) : caught(error);
            }
            return said + " " + tree(dir);
        } finally {
            r4clean(dir);
        }
    }

    static String r4op(String route, Path dir) throws Exception {
        switch (route) {
            // Files.create*, copy and move over files, directories and paths below a file.
            case "r4.cd.ef": Files.createDirectories(dir.resolve("ef")); return "ok";
            case "r4.cd.under.ef": Files.createDirectory(dir.resolve("ef/x")); return "ok";
            case "r4.cd.missing": Files.createDirectory(dir.resolve("missing/x")); return "ok";
            case "r4.cf.ef": Files.createFile(dir.resolve("ef")); return "ok";
            case "r4.cd.nd": Files.createDirectory(dir.resolve("nd")); return "ok";
            case "r4.cf.nd.f": Files.createFile(dir.resolve("nd/f")); return "ok";
            case "r4.cds.nd": Files.createDirectories(dir.resolve("nd")); return "ok";
            case "r4.cds.new": Files.createDirectories(dir.resolve("a/b/c")); return "ok";
            case "r4.cds.under.ef": Files.createDirectories(dir.resolve("ef/y/z")); return "ok";
            case "r4.cd.new": Files.createDirectory(dir.resolve("fresh")); return "ok";
            case "r4.cf.new": Files.createFile(dir.resolve("fresh")); return "ok";
            case "r4.cf.under.ef": Files.createFile(dir.resolve("ef/x")); return "ok";
            case "r4.copy.ef.under": Files.copy(dir.resolve("ef"), dir.resolve("ef/x")); return "ok";
            case "r4.copy.ef.nd.replace":
                Files.copy(dir.resolve("ef"), dir.resolve("nd"), java.nio.file.StandardCopyOption.REPLACE_EXISTING);
                return "ok";
            case "r4.copy.ok": Files.copy(dir.resolve("ef"), dir.resolve("cp")); return "ok";
            case "r4.move.ok": Files.move(dir.resolve("ef"), dir.resolve("mv")); return "ok";
            case "r4.move.replace":
                Files.move(dir.resolve("ef"), dir.resolve("nd/f"), java.nio.file.StandardCopyOption.REPLACE_EXISTING);
                return "ok";
            case "r4.copy.exists": Files.copy(dir.resolve("ef"), dir.resolve("nd/f")); return "ok";
            case "r4.move.nd": Files.move(dir.resolve("nd"), dir.resolve("mv")); return "ok";
            case "r4.copy.nd": Files.copy(dir.resolve("nd"), dir.resolve("cp")); return "ok";
            case "r4.move.missing": Files.move(dir.resolve("none"), dir.resolve("x")); return "ok";
            case "r4.copy.missing": Files.copy(dir.resolve("none"), dir.resolve("x")); return "ok";
            case "r4.copy.to.missingparent": Files.copy(dir.resolve("ef"), dir.resolve("none/x")); return "ok";
            case "r4.move.to.missingparent": Files.move(dir.resolve("ef"), dir.resolve("none/x")); return "ok";

            // Dot segments through a missing directory or a file.
            case "r4.dot.file.delete.dotdot": return String.valueOf(new File(at(dir, "ed/x/..")).delete());
            case "r4.dot.file.delete.dot": return String.valueOf(new File(at(dir, "ef/.")).delete());
            case "r4.dot.file.exists.dotdot": {
                File file = new File(at(dir, "ed/x/.."));
                return file.exists() + "," + file.isDirectory() + "," + file.isFile();
            }
            case "r4.dot.file.exists.dot": {
                File file = new File(at(dir, "ef/."));
                return file.exists() + "," + file.isDirectory() + "," + file.isFile() + "," + file.length();
            }
            case "r4.dot.nio.exists": return String.valueOf(Files.exists(Path.of(at(dir, "ed/x/.."))));
            case "r4.dot.nio.delete": Files.delete(Path.of(at(dir, "ed/x/.."))); return "ok";
            case "r4.dot.nio.deleteifexists": return String.valueOf(Files.deleteIfExists(Path.of(at(dir, "ed/x/.."))));
            case "r4.dot.nio.move": Files.move(Path.of(at(dir, "ed/..")), Path.of(at(dir, "mv"))); return "ok";
            case "r4.dot.nio.copy": Files.copy(Path.of(at(dir, "ed/..")), Path.of(at(dir, "cp"))); return "ok";
            case "r4.dot.nio.isdir": return String.valueOf(Files.isDirectory(Path.of(at(dir, "ed/x/.."))));
            case "r4.dot.nio.isfile": return String.valueOf(Files.isRegularFile(Path.of(at(dir, "ef/."))));

            // NUL, a name that is too long and the empty path.
            case "r4.nul.createfile": Files.createFile(Path.of(at(dir, "a\0b"))); return "ok";
            case "r4.nul.createdir": Files.createDirectory(Path.of(at(dir, "a\0b"))); return "ok";
            case "r4.nul.createdirs": Files.createDirectories(Path.of(at(dir, "a\0b"))); return "ok";
            case "r4.nul.copyto": Files.copy(dir.resolve("ef"), Path.of(at(dir, "a\0b"))); return "ok";
            case "r4.nul.moveto": Files.move(dir.resolve("ef"), Path.of(at(dir, "a\0b"))); return "ok";
            case "r4.nul.delete": Files.delete(Path.of(at(dir, "a\0b"))); return "ok";
            case "r4.nul.canonical": return new File(at(dir, "a\0b")).getCanonicalPath();
            case "r4.long.createdir": Files.createDirectory(dir.resolve("N".repeat(300))); return "ok";
            case "r4.long.createfile": Files.createFile(dir.resolve("N".repeat(300))); return "ok";
            case "r4.long.delete": Files.delete(dir.resolve("N".repeat(300))); return "ok";
            case "r4.long.copyto": Files.copy(dir.resolve("ef"), dir.resolve("N".repeat(300))); return "ok";
            case "r4.empty.createdir": Files.createDirectory(Path.of("")); return "ok";
            case "r4.empty.createfile": Files.createFile(Path.of("")); return "ok";
            case "r4.empty.move": Files.move(Path.of(""), dir.resolve("x")); return "ok";
            case "r4.empty.copy": Files.copy(Path.of(""), dir.resolve("x")); return "ok";
            case "r4.empty.exists": return String.valueOf(Files.exists(Path.of("")));
            case "r4.empty.file.exists": return String.valueOf(new File("").exists());

            // The message of a file that is not there, and a path below a file.
            case "r4.fnf.fis": new FileInputStream(at(dir, "missing")); return "ok";
            case "r4.fnf.fr": new FileReader(at(dir, "missing")); return "ok";
            case "r4.fnf.fis.file": new FileInputStream(new File(at(dir, "missing"))); return "ok";
            case "r4.fnf.under.fis": new FileInputStream(at(dir, "ef/x")); return "ok";
            case "r4.fnf.under.fr": new FileReader(at(dir, "ef/x")); return "ok";
            case "r4.nio.newbr.missing": Files.newBufferedReader(dir.resolve("missing")); return "ok";
            case "r4.nio.newis.missing": Files.newInputStream(dir.resolve("missing")); return "ok";
            case "r4.nio.readstring.under": Files.readString(dir.resolve("ef/x")); return "ok";
            case "r4.nio.newbr.under": Files.newBufferedReader(dir.resolve("ef/x")); return "ok";
            case "r4.nio.ws.write.under":
                Files.writeString(dir.resolve("ef/x"), "a", StandardOpenOption.WRITE);
                return "ok";
            case "r4.nio.ws.append.under":
                Files.writeString(dir.resolve("ef/x"), "a", StandardOpenOption.APPEND);
                return "ok";
            case "r4.nio.ws.write.missing":
                Files.writeString(dir.resolve("none"), "a", StandardOpenOption.WRITE);
                return "ok";
            case "r4.nio.delete.under": Files.delete(dir.resolve("ef/x")); return "ok";
            case "r4.nio.deleteifexists.under": return String.valueOf(Files.deleteIfExists(dir.resolve("ef/x")));
            case "r4.file.delete.under": return String.valueOf(new File(at(dir, "ef/x")).delete());
            case "r4.nio.exists.under":
                return Files.exists(dir.resolve("ef/x")) + "," + Files.isRegularFile(dir.resolve("ef/x"));
            default:
                return "unknown op";
        }
    }

    /** A call's result, or its exception with the message. */
    static String full(Call call) {
        try {
            return "ok " + describe(call.call());
        } catch (Throwable error) {
            return exc(error);
        }
    }

    static String at(Path dir, String relative) {
        return dir + "/" + relative;
    }

    static byte[] abcdef() {
        return "abcdef\nghi\n".getBytes(StandardCharsets.US_ASCII);
    }

    static Path r4file() throws IOException {
        Path file = Path.of("u1-r4.bin");
        Files.write(file, abcdef());
        return file;
    }

    static String r4read(R4Row row) throws Exception {
        Path file = r4file();
        try {
            return row.run(file);
        } finally {
            Files.deleteIfExists(file);
        }
    }

    static String route4(String route, String c, String t) throws Exception {
        if (route.startsWith("r4.cd.") || route.startsWith("r4.cf.") || route.startsWith("r4.cds.")
            || route.startsWith("r4.copy.") || route.startsWith("r4.move.") || route.startsWith("r4.dot.")
            || route.startsWith("r4.nul.") || route.startsWith("r4.long.") || route.startsWith("r4.empty.")
            || route.startsWith("r4.fnf.") || route.startsWith("r4.nio.") || route.startsWith("r4.file.")) {
            return r4fs(route);
        }
        if (route.startsWith("r4.prop.m.")) {
            String key = route.substring("r4.prop.m.".length());
            return "defined " + (System.getProperty(key) != null);
        }
        switch (route) {
            // A reader over a stream that was read already, or that another reader holds.
            case "r4.f1.fis.read1.isr":
                return r4read(file -> {
                    FileInputStream in = new FileInputStream(file.toFile());
                    int first = in.read();
                    Reader reader = new InputStreamReader(in, StandardCharsets.UTF_8);
                    return first + " " + readChars(reader);
                });
            case "r4.f1.fis.skip.br":
                return r4read(file -> {
                    FileInputStream in = new FileInputStream(file.toFile());
                    long skipped = in.skip(3);
                    BufferedReader reader = new BufferedReader(new InputStreamReader(in));
                    return skipped + " " + units(reader.readLine());
                });
            case "r4.f1.nio.read2.isr":
                return r4read(file -> {
                    InputStream in = Files.newInputStream(file);
                    int a = in.read();
                    int b = in.read();
                    Reader reader = new InputStreamReader(in, StandardCharsets.UTF_8);
                    return a + " " + b + " " + readChars(reader);
                });
            case "r4.f1.bis.read.isr":
                return r4read(file -> {
                    BufferedInputStream in = new BufferedInputStream(new FileInputStream(file.toFile()));
                    int first = in.read();
                    Reader reader = new InputStreamReader(in, StandardCharsets.UTF_8);
                    return first + " " + readChars(reader);
                });
            case "r4.f1.fis.then.bis.isr":
                return r4read(file -> {
                    FileInputStream raw = new FileInputStream(file.toFile());
                    int first = raw.read();
                    BufferedInputStream in = new BufferedInputStream(raw);
                    Reader reader = new InputStreamReader(in, StandardCharsets.UTF_8);
                    return first + " " + readChars(reader);
                });
            case "r4.f1.fis.read1.br":
                return r4read(file -> {
                    FileInputStream in = new FileInputStream(file.toFile());
                    int first = in.read();
                    BufferedReader reader = new BufferedReader(new InputStreamReader(in));
                    return first + " " + units(reader.readLine());
                });
            case "r4.f1.two.isr":
                return r4read(file -> {
                    FileInputStream in = new FileInputStream(file.toFile());
                    Reader one = new InputStreamReader(in, StandardCharsets.UTF_8);
                    String first = readChars(one);
                    Reader two = new InputStreamReader(in, StandardCharsets.UTF_8);
                    return first + " | " + readChars(two);
                });
            case "r4.f1.avail.isr":
                return r4read(file -> {
                    FileInputStream in = new FileInputStream(file.toFile());
                    int available = in.available();
                    Reader reader = new InputStreamReader(in, StandardCharsets.UTF_8);
                    return available + " " + readChars(reader);
                });
            case "r4.f1.fresh.isr":
                return r4read(file -> {
                    Reader reader = new InputStreamReader(new FileInputStream(file.toFile()), StandardCharsets.UTF_8);
                    return readChars(reader);
                });
            case "r4.f1.isr.noread.isr2":
                return r4read(file -> {
                    FileInputStream in = new FileInputStream(file.toFile());
                    Reader one = new InputStreamReader(in, StandardCharsets.UTF_8);
                    Reader two = new InputStreamReader(in, StandardCharsets.UTF_8);
                    String second = readChars(two);
                    return second + " | " + readChars(one);
                });
            case "r4.f1.fresh.br":
                return r4read(file -> {
                    BufferedReader reader = new BufferedReader(new InputStreamReader(new FileInputStream(file.toFile())));
                    return lineList(reader);
                });
            case "r4.f1.nio.fresh.isr":
                return r4read(file -> {
                    Reader reader = new InputStreamReader(Files.newInputStream(file), StandardCharsets.UTF_8);
                    return readChars(reader);
                });

            // A write to a closed stream: `Files.newOutputStream`'s and a `FileOutputStream`.
            case "r4.os.int":
                return r4os(true, o -> o.write(2));
            case "r4.os.arr":
                return r4os(true, o -> o.write(new byte[] {1, 2}));
            case "r4.os.range":
                return r4os(true, o -> o.write(new byte[] {1, 2}, 0, 2));
            case "r4.os.zero":
                return r4os(true, o -> o.write(new byte[] {1, 2}, 0, 0));
            case "r4.os.range.offset":
                return r4os(true, o -> o.write(new byte[] {1, 2}, 1, 0));
            case "r4.os.flush":
                return r4os(true, o -> o.flush());
            case "r4.os.close2":
                return r4os(true, o -> o.close());
            case "r4.fos.int":
                return r4os(false, o -> o.write(2));
            case "r4.fos.arr":
                return r4os(false, o -> o.write(new byte[] {1, 2}));
            case "r4.fos.range":
                return r4os(false, o -> o.write(new byte[] {1, 2}, 0, 2));
            case "r4.fos.zero":
                return r4os(false, o -> o.write(new byte[] {1, 2}, 0, 0));
            case "r4.fos.flush":
                return r4os(false, o -> o.flush());
            case "r4.fos.close2":
                return r4os(false, o -> o.close());

            // Reader.skip over every reader class.
            case "r4.skip.fr":
                return r4read(file -> {
                    FileReader reader = new FileReader(file.toFile());
                    long skipped = reader.skip(3);
                    return skipped + " " + units(String.valueOf((char) reader.read()));
                });
            case "r4.skip.br":
                return r4read(file -> {
                    BufferedReader reader = new BufferedReader(new FileReader(file.toFile()));
                    long skipped = reader.skip(3);
                    return skipped + " " + units(String.valueOf((char) reader.read()));
                });
            case "r4.skip.reader":
                return r4read(file -> {
                    Reader reader = new FileReader(file.toFile());
                    long skipped = reader.skip(3L);
                    return skipped + " " + units(String.valueOf((char) reader.read()));
                });
            case "r4.skip.isr":
                return r4read(file -> {
                    Reader reader = new InputStreamReader(new FileInputStream(file.toFile()), StandardCharsets.UTF_8);
                    long skipped = reader.skip(3);
                    return skipped + " " + units(String.valueOf((char) reader.read()));
                });
            case "r4.skip.past":
                return r4read(file -> {
                    FileReader reader = new FileReader(file.toFile());
                    long skipped = reader.skip(100);
                    return skipped + " " + reader.read();
                });
            case "r4.skip.neg.br":
                return r4read(file -> full(() -> new BufferedReader(new FileReader(file.toFile())).skip(-1)));
            case "r4.skip.neg.fr":
                return r4read(file -> full(() -> new FileReader(file.toFile()).skip(-1)));
            case "r4.skip.sr":
                return r4read(file -> {
                    Reader reader = new StringReader("abcdef");
                    long skipped = reader.skip(2);
                    return skipped + " " + units(String.valueOf((char) reader.read()));
                });
            case "r4.skip.then.read":
                return r4read(file -> {
                    BufferedReader reader = new BufferedReader(new FileReader(file.toFile()));
                    String first = reader.readLine();
                    long skipped = reader.skip(2);
                    return units(first) + " " + skipped + " " + units(String.valueOf((char) reader.read()));
                });
            case "r4.skip.pair.split.fr":
                return r4read(file -> {
                    Files.writeString(file, "\uD83D\uDE00b", StandardCharsets.UTF_8);
                    FileReader reader = new FileReader(file.toFile(), StandardCharsets.UTF_8);
                    long skipped = reader.skip(1);
                    return skipped + " " + reader.read() + "," + reader.read() + "," + reader.read();
                });
            case "r4.skip.pair.split.br":
                return r4read(file -> {
                    Files.writeString(file, "\uD83D\uDE00b", StandardCharsets.UTF_8);
                    BufferedReader reader = new BufferedReader(new FileReader(file.toFile(), StandardCharsets.UTF_8));
                    long skipped = reader.skip(1);
                    return skipped + " " + reader.read() + "," + reader.read() + "," + reader.read();
                });
            case "r4.skip.pair.split.sr":
                return r4read(file -> {
                    Reader reader = new StringReader("\uD83D\uDE00b");
                    long skipped = reader.skip(1);
                    return skipped + " " + reader.read() + "," + reader.read() + "," + reader.read();
                });
            case "r4.skip.pair.split.readline":
                return r4read(file -> {
                    Files.writeString(file, "\uD83D\uDE00\nb", StandardCharsets.UTF_8);
                    BufferedReader reader = new BufferedReader(new FileReader(file.toFile(), StandardCharsets.UTF_8));
                    long skipped = reader.skip(1);
                    return skipped + " " + units(reader.readLine()) + " " + units(reader.readLine());
                });
            case "r4.skip.pair.whole.fr":
                return r4read(file -> {
                    Files.writeString(file, "\uD83D\uDE00b", StandardCharsets.UTF_8);
                    FileReader reader = new FileReader(file.toFile(), StandardCharsets.UTF_8);
                    long skipped = reader.skip(2);
                    return skipped + " " + reader.read() + "," + reader.read();
                });
            case "r4.skip.pair.whole.sr":
                return r4read(file -> {
                    Reader reader = new StringReader("\uD83D\uDE00b");
                    long skipped = reader.skip(2);
                    return skipped + " " + reader.read() + "," + reader.read();
                });
            case "r4.skip.utf8.split.fis":
                return r4read(file -> {
                    Files.writeString(file, "\u00E9b", StandardCharsets.UTF_8);
                    FileInputStream in = new FileInputStream(file.toFile());
                    long skipped = in.skip(1);
                    return skipped + " " + in.read() + "," + in.read() + "," + in.read();
                });
            case "r4.skip.utf8.whole.fis":
                return r4read(file -> {
                    Files.writeString(file, "\u00E9b", StandardCharsets.UTF_8);
                    FileInputStream in = new FileInputStream(file.toFile());
                    long skipped = in.skip(2);
                    return skipped + " " + in.read() + "," + in.read();
                });
            case "r4.skip.utf8.split.bais":
                return r4read(file -> {
                    InputStream in = new ByteArrayInputStream("\u00E9b".getBytes(StandardCharsets.UTF_8));
                    long skipped = in.skip(1);
                    return skipped + " " + in.read() + "," + in.read() + "," + in.read();
                });
            case "r4.skip.utf8.whole.bais":
                return r4read(file -> {
                    InputStream in = new ByteArrayInputStream("\u00E9b".getBytes(StandardCharsets.UTF_8));
                    long skipped = in.skip(2);
                    return skipped + " " + in.read() + "," + in.read();
                });
            case "r4.spill.small.utf8":
                return r4read(file -> {
                    Writer writer = new FileWriter(file.toFile(), StandardCharsets.UTF_8);
                    for (int i = 0; i < 600; i++) {
                        writer.write("A");
                    }
                    long held = file.toFile().length();
                    writer.close();
                    return held + " " + file.toFile().length();
                });
            case "r4.spill.small.utf16":
                return r4read(file -> {
                    Writer writer = new OutputStreamWriter(new FileOutputStream(file.toFile()), StandardCharsets.UTF_16);
                    for (int i = 0; i < 300; i++) {
                        writer.write("A");
                    }
                    long held = file.toFile().length();
                    writer.close();
                    return held + " " + file.toFile().length();
                });
            case "r4.spill.under.utf8":
                return r4read(file -> {
                    Writer writer = new FileWriter(file.toFile(), StandardCharsets.UTF_8);
                    for (int i = 0; i < 170; i++) {
                        writer.write("\u00E9");
                    }
                    long held = file.toFile().length();
                    writer.close();
                    return held + " " + file.toFile().length();
                });
            case "r4.skip.zero":
                return r4read(file -> {
                    FileReader reader = new FileReader(file.toFile());
                    long skipped = reader.skip(0);
                    return skipped + " " + units(String.valueOf((char) reader.read()));
                });

            // System.getProperty.
            case "r4.prop.exact": {
                StringBuilder out = new StringBuilder();
                for (String key : new String[] {
                    "path.separator", "java.io.tmpdir", "java.specification.version", "java.version",
                    "java.class.version", "file.separator", "line.separator", "file.encoding", "os.name"}) {
                    out.append(key).append('=').append(units(String.valueOf(System.getProperty(key)))).append(';');
                }
                return out.toString();
            }
            case "r4.prop.null":
                return exc(captured(() -> System.getProperty(null)));
            case "r4.prop.empty":
                return exc(captured(() -> System.getProperty("")));
            case "r4.prop.null2":
                return exc(captured(() -> System.getProperty(null, "d")));
            case "r4.prop.empty2":
                return exc(captured(() -> System.getProperty("", "d")));
            case "r4.prop.default":
                return System.getProperty("u1.never.set.zz", "d") + " " + System.getProperty("path.separator", "d")
                    + " " + System.getProperty("u1.never.set.zz");

            // A read the runtime counts, in the loop that ends on -1.
            case "r4.loop.fr.rewrite":
                return r4read(file -> {
                    Reader reader = new FileReader(file.toFile());
                    Files.writeString(file, "XYZ");
                    StringBuilder out = new StringBuilder();
                    int next;
                    int guard = 0;
                    while ((next = reader.read()) != -1 && guard++ < 50) {
                        out.append((char) next);
                    }
                    return units(out.toString());
                });
            case "r4.loop.isr.bais":
                return r4read(file -> {
                    Reader reader = new InputStreamReader(new ByteArrayInputStream("abc".getBytes(StandardCharsets.UTF_8)), "UTF-8");
                    StringBuilder out = new StringBuilder();
                    int next;
                    int guard = 0;
                    while ((next = reader.read()) != -1 && guard++ < 50) {
                        out.append((char) next);
                    }
                    return units(out.toString());
                });
            case "r4.loop.br.rewrite":
                return r4read(file -> {
                    BufferedReader reader = new BufferedReader(new FileReader(file.toFile()));
                    Files.writeString(file, "XYZ");
                    StringBuilder out = new StringBuilder();
                    int next;
                    int guard = 0;
                    while ((next = reader.read()) != -1 && guard++ < 50) {
                        out.append((char) next);
                    }
                    return units(out.toString());
                });
            default:
                return "unknown route";
        }
    }

    static Throwable captured(Call call) {
        try {
            call.call();
            return new IllegalStateException("no exception");
        } catch (Throwable error) {
            return error;
        }
    }

    interface Use {
        void use(OutputStream stream) throws Exception;
    }

    /** What `use` does to a stream already closed: the stream `Files.newOutputStream` or `new FileOutputStream` opens. */
    static String r4os(boolean channel, Use use) throws Exception {
        Path file = Path.of("u1-r4.bin");
        try {
            OutputStream stream = channel ? Files.newOutputStream(file) : new FileOutputStream(file.toFile());
            stream.write(1);
            stream.close();
            String said;
            try {
                use.use(stream);
                said = "ok";
            } catch (Throwable error) {
                said = exc(error);
            }
            return said + " " + hex(Files.readAllBytes(file));
        } finally {
            Files.deleteIfExists(file);
        }
    }

    // ---- The second review of the writer family (`R5_ROUTES`). ----

    static String r5(String route) throws Exception {
        String[] part = route.split("\\.");
        switch (part[1]) {
            case "u8": return r5utf8(part[2], part[3]);
            case "dec": return r5decoder(part[2], part[3]);
            case "wr": return r5writers(route.substring("r5.wr.".length()));
            case "ps": return r5print(part[2], part[3]);
            case "cl": return r5closed(part[2], part[3]);
            case "nul": return r5open(part[2], part[3]);
            case "path": return r5path(route.substring("r5.path.".length()));
            case "ws": return r5writeString(route.substring("r5.ws.".length()));
            default: return r5size(part[2]);
        }
    }

    static void r5put(Path path, byte[] bytes) throws IOException {
        FileOutputStream out = new FileOutputStream(path.toFile());
        out.write(bytes);
        out.close();
    }

    static String r5utf8(String source, String reader) throws Exception {
        Path path = path();
        String read = source;
        switch (source) {
            case "be": Files.writeString(path, "A", StandardCharsets.UTF_16BE); break;
            case "le": Files.writeString(path, "A", StandardCharsets.UTF_16LE); break;
            case "bom": Files.writeString(path, "A", StandardCharsets.UTF_16); break;
            case "latin": Files.writeString(path, "\u00e9", StandardCharsets.ISO_8859_1); break;
            case "mix":
                Files.writeString(path, "a", StandardCharsets.UTF_8);
                Files.writeString(path, "b", StandardCharsets.UTF_16, StandardOpenOption.CREATE,
                    StandardOpenOption.APPEND);
                break;
            case "surr": r5put(path, new byte[] {(byte) 0xed, (byte) 0xa0, (byte) 0x80}); break;
            case "list": Files.write(path, List.of("A"), StandardCharsets.UTF_16BE); break;
            case "fos": r5put(path, new byte[] {0, 0x41, (byte) 0xc3, (byte) 0xa9}); break;
            case "ok": Files.writeString(path, "a\u00e9\u4e2d"); break;
            default: {
                Path from = path();
                Files.writeString(from, "A", StandardCharsets.UTF_16BE);
                if (source.equals("mv")) {
                    Files.move(from, path);
                } else {
                    Files.copy(from, path);
                }
            }
        }
        switch (reader) {
            case "rs": return units(Files.readString(path));
            case "ral": {
                List<String> lines = Files.readAllLines(path);
                return lines.size() + ": " + units(String.join("|", lines));
            }
            case "lines": return units(String.join("|", Files.lines(path).toList()));
            case "nbr": {
                try (BufferedReader in = Files.newBufferedReader(path)) {
                    return r5drain(in);
                }
            }
            case "fr": {
                try (Reader in = new FileReader(path.toFile())) {
                    return r5drain(in);
                }
            }
            case "fru": {
                try (Reader in = new FileReader(path.toFile(), StandardCharsets.UTF_8)) {
                    return r5drain(in);
                }
            }
            case "isr": {
                try (Reader in = new InputStreamReader(new FileInputStream(path.toFile()),
                        StandardCharsets.UTF_8)) {
                    return r5drain(in);
                }
            }
            case "isn": {
                try (Reader in = new InputStreamReader(Files.newInputStream(path))) {
                    return r5drain(in);
                }
            }
            default: {
                try (BufferedReader in = new BufferedReader(new FileReader(path.toFile()))) {
                    return units(String.valueOf(in.readLine()));
                }
            }
        }
    }

    static String r5drain(Reader in) throws IOException {
        StringBuilder out = new StringBuilder();
        for (int unit = in.read(); unit != -1; unit = in.read()) {
            out.append(unit).append(' ');
        }
        return out.length() == 0 ? "-" : out.toString().trim();
    }

    static String r5decoder(String action, String source) throws Exception {
        java.nio.charset.CharsetDecoder decoder = StandardCharsets.UTF_8.newDecoder();
        if (action.equals("ignore")) {
            decoder.onMalformedInput(java.nio.charset.CodingErrorAction.IGNORE);
        } else if (action.startsWith("replace")) {
            decoder.onMalformedInput(java.nio.charset.CodingErrorAction.REPLACE);
            if (action.equals("replaceq")) {
                decoder.replaceWith("?");
            }
        }
        InputStream stream;
        if (source.equals("res")) {
            stream = Probe.class.getResourceAsStream("/demo/Probe.class");
        } else {
            Path path = path();
            switch (source) {
                case "ff": r5put(path, new byte[] {(byte) 0xff}); break;
                case "ascii": r5put(path, new byte[] {0x41}); break;
                case "e9": Files.writeString(path, "\u00e9", StandardCharsets.ISO_8859_1); break;
                case "bom": Files.writeString(path, "A", StandardCharsets.UTF_16); break;
                default: Files.writeString(path, "A", StandardCharsets.UTF_16BE); break;
            }
            stream = new FileInputStream(path.toFile());
        }
        try (Reader in = new InputStreamReader(stream, decoder)) {
            StringBuilder out = new StringBuilder();
            for (int i = 0; i < 4; i++) {
                out.append(in.read()).append(' ');
            }
            return out.toString().trim();
        }
    }

    static String r5text(Object text) {
        String value = String.valueOf(text);
        return value.length() == 0 ? "-" : value.replace("\n", "\\n");
    }

    static String r5writers(String shape) throws Exception {
        StringWriter sw = new StringWriter();
        switch (shape) {
            case "sw.pw": {
                PrintWriter pw = new PrintWriter(sw);
                pw.print("hello");
                return r5text(sw.toString());
            }
            case "sw.pw.lines": {
                PrintWriter pw = new PrintWriter(sw);
                pw.println("a");
                pw.printf("%d;", 7);
                pw.write(66);
                pw.append('c').append("de");
                pw.print(new char[] {'f'});
                return r5text(sw);
            }
            case "sw.pw.object": {
                new PrintWriter(sw).println(new IOException("boom"));
                return r5text(sw.toString());
            }
            case "sw.pw.stack": {
                PrintWriter pw = new PrintWriter(sw);
                new IOException("boom").printStackTrace(pw);
                return r5text(sw.toString().startsWith("java.io.IOException: boom"));
            }
            case "sw.pw.buffer": {
                new PrintWriter(sw).write("hi");
                return r5text(sw.getBuffer().toString());
            }
            case "sw.pw.valueof": {
                new PrintWriter(sw).write("hi");
                return r5text(String.valueOf(sw));
            }
            case "sw.pw.concat": {
                new PrintWriter(sw, false).print("hi");
                return r5text("<" + sw + ">");
            }
            case "sw.bw.unflushed": {
                new BufferedWriter(sw).write("hello");
                return r5text(sw.toString());
            }
            case "sw.bw.buffer": {
                new BufferedWriter(sw).write("hello");
                return r5text(sw.getBuffer().toString());
            }
            case "sw.bw.valueof": {
                new BufferedWriter(sw).write("hello");
                return r5text(String.valueOf(sw));
            }
            case "sw.bw.concat": {
                new BufferedWriter(sw).write("hello");
                return r5text("<" + sw + ">");
            }
            case "sw.bw.format": {
                new BufferedWriter(sw).write("hello");
                return r5text(String.format("%s", sw));
            }
            case "sw.bw.sbappend": {
                new BufferedWriter(sw).write("hello");
                return r5text(new StringBuilder("<").append(sw).append(">"));
            }
            case "sw.sw.close": {
                BufferedWriter bw = new BufferedWriter(sw);
                bw.write("1");
                sw.flush();
                sw.close();
                bw.flush();
                return r5text(sw.toString());
            }
            case "baos.sink.close": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                OutputStreamWriter osw = new OutputStreamWriter(bytes, StandardCharsets.UTF_8);
                osw.write("1");
                bytes.flush();
                bytes.close();
                osw.close();
                return hex(bytes.toByteArray());
            }
            case "file.il.ps.under": {
                Path path = path();
                PrintStream ps = new PrintStream(new FileOutputStream(path.toFile()));
                PrintWriter pw = new PrintWriter(ps);
                pw.print("a");
                ps.print("b");
                pw.close();
                return fileHex(path);
            }
            case "baos.ps.shared": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                PrintStream ps = new PrintStream(bytes);
                PrintWriter pw = new PrintWriter(ps);
                pw.print("a");
                ps.print("b");
                pw.close();
                return hex(bytes.toByteArray());
            }
            case "sw.bw.flushed": {
                BufferedWriter bw = new BufferedWriter(sw);
                bw.write("hello");
                bw.flush();
                return r5text(sw.toString());
            }
            case "sw.bw.closed": {
                BufferedWriter bw = new BufferedWriter(sw);
                bw.write("hello");
                bw.close();
                return r5text(sw.toString());
            }
            case "sw.bw.empty": {
                new BufferedWriter(sw).write("");
                return r5text(sw.toString());
            }
            case "sw.bw.newline": {
                BufferedWriter bw = new BufferedWriter(sw, 4);
                bw.write('a');
                bw.newLine();
                bw.append("b");
                bw.flush();
                return r5text(sw.toString());
            }
            case "sw.pwbw.unflushed": {
                new PrintWriter(new BufferedWriter(sw)).println("hello");
                return r5text(sw.toString());
            }
            case "sw.pwbw.flushed": {
                PrintWriter pw = new PrintWriter(new BufferedWriter(sw));
                pw.println("hello");
                pw.flush();
                return r5text(sw.toString());
            }
            case "sw.pwbw.closed": {
                try (PrintWriter pw = new PrintWriter(new BufferedWriter(sw))) {
                    pw.print("hello");
                }
                return r5text(sw.toString());
            }
            case "sw.pwbw.autoflush": {
                new PrintWriter(new BufferedWriter(sw), true).println("hello");
                return r5text(sw.toString());
            }
            case "sw.bw.flush.then": {
                BufferedWriter bw = new BufferedWriter(sw);
                bw.write("1");
                bw.flush();
                sw.write("2");
                return r5text(sw.toString());
            }
            case "sw.bw.close.then": {
                BufferedWriter bw = new BufferedWriter(sw);
                bw.write("1");
                bw.close();
                sw.write("2");
                return r5text(sw.toString());
            }
            case "sw.il.bw.sw": {
                BufferedWriter bw = new BufferedWriter(sw);
                bw.write("1");
                sw.write("2");
                bw.close();
                return r5text(sw.toString());
            }
            case "sw.il.bw.sw.after": {
                BufferedWriter bw = new BufferedWriter(sw);
                bw.write("1");
                sw.write("2");
                bw.flush();
                sw.write("3");
                return r5text(sw.getBuffer().toString());
            }
            case "sw.il.printf": {
                BufferedWriter bw = new BufferedWriter(sw);
                bw.write("1");
                new PrintWriter(sw).printf("%d", 2);
                bw.flush();
                return r5text(sw.toString());
            }
            case "sw.il.append": {
                BufferedWriter bw = new BufferedWriter(sw);
                bw.write("1");
                sw.append('2');
                bw.flush();
                return r5text(sw.toString());
            }
            case "sw.il.bw.pw": {
                BufferedWriter bw = new BufferedWriter(sw);
                PrintWriter pw = new PrintWriter(sw);
                bw.write("a");
                pw.write("b");
                bw.flush();
                return r5text(sw.toString());
            }
            case "sw.il.sw.bw": {
                BufferedWriter bw = new BufferedWriter(sw);
                sw.write("a");
                bw.write("b");
                bw.flush();
                return r5text(sw.toString());
            }
            case "sw.il.bw.bw": {
                BufferedWriter one = new BufferedWriter(sw);
                BufferedWriter two = new BufferedWriter(sw);
                one.write("a");
                two.write("b");
                two.flush();
                one.flush();
                return r5text(sw.toString());
            }
            case "sw.il.bw.under": {
                BufferedWriter under = new BufferedWriter(sw);
                BufferedWriter over = new BufferedWriter(under);
                under.write("a");
                over.write("b");
                over.flush();
                return r5text(sw.toString());
            }
            case "baos.il.bw.osw": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                OutputStreamWriter osw = new OutputStreamWriter(bytes, StandardCharsets.UTF_8);
                BufferedWriter bw = new BufferedWriter(osw);
                bw.write("1");
                osw.write("2");
                bw.close();
                return hex(bytes.toByteArray());
            }
            case "baos.il.osw.bw": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                OutputStreamWriter osw = new OutputStreamWriter(bytes, StandardCharsets.UTF_8);
                BufferedWriter bw = new BufferedWriter(osw);
                osw.write("2");
                bw.write("1");
                bw.close();
                return hex(bytes.toByteArray());
            }
            case "baos.il.pw.osw": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                OutputStreamWriter osw = new OutputStreamWriter(bytes, StandardCharsets.UTF_8);
                PrintWriter pw = new PrintWriter(osw);
                pw.print("a");
                osw.write("b");
                pw.print("c");
                osw.close();
                return hex(bytes.toByteArray());
            }
            case "baos.il.osw.ps": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                PrintStream ps = new PrintStream(bytes);
                OutputStreamWriter osw = new OutputStreamWriter(ps, StandardCharsets.UTF_8);
                osw.write("a");
                ps.print("b");
                osw.close();
                return hex(bytes.toByteArray());
            }
            case "file.il.bw.fw": {
                Path path = path();
                FileWriter fw = new FileWriter(path.toFile());
                BufferedWriter bw = new BufferedWriter(fw);
                bw.write("1");
                fw.write("2");
                bw.close();
                return fileHex(path);
            }
            case "file.il.bw.osw": {
                Path path = path();
                OutputStreamWriter osw = new OutputStreamWriter(new FileOutputStream(path.toFile()));
                BufferedWriter bw = new BufferedWriter(osw);
                bw.write("1");
                osw.write("2");
                bw.close();
                return fileHex(path);
            }
            case "file.il.fw.bw": {
                Path path = path();
                FileWriter fw = new FileWriter(path.toFile());
                BufferedWriter bw = new BufferedWriter(fw);
                fw.write("2");
                bw.write("1");
                bw.close();
                return fileHex(path);
            }
            default: {
                Path path = path();
                FileWriter fw = new FileWriter(path.toFile());
                PrintWriter pw = new PrintWriter(fw);
                pw.print("a");
                fw.write("b");
                pw.close();
                return fileHex(path);
            }
        }
    }

    static String r5print(String shape, String name) throws Exception {
        Charset charset = name.equals("utf16") ? StandardCharsets.UTF_16
            : name.equals("utf16be") ? StandardCharsets.UTF_16BE : StandardCharsets.UTF_8;
        Path path = path();
        PrintStream ps = new PrintStream(new FileOutputStream(path.toFile()), false, charset);
        switch (shape) {
            case "print": ps.print(""); ps.print("A"); break;
            case "chars": ps.print(new char[0]); ps.print(new char[] {'A'}); break;
            case "printf": ps.printf(""); ps.printf("%s", "A"); break;
            case "append": ps.append(""); ps.append('A'); break;
            case "writestr": ps.print(""); ps.print(""); ps.print('A'); break;
            case "flush": ps.print(""); ps.flush(); ps.print("A"); break;
            case "close": ps.print(""); break;
            case "mid": ps.print("A"); ps.print(""); ps.print("B"); break;
            case "println": ps.print(""); ps.println("A"); ps.print(""); break;
            default: ps.print("A"); ps.print("B"); break;
        }
        // The length while the stream is open is what the prints have put into the file.
        long open = path.toFile().length();
        ps.close();
        return open + " " + fileHex(path);
    }

    static Object r5sink(String target, Path path) throws Exception {
        Object sink;
        switch (target) {
            case "fost":
            case "fos": sink = new FileOutputStream(path.toFile()); break;
            case "nos": sink = Files.newOutputStream(path); break;
            case "osfos": sink = (OutputStream) new FileOutputStream(path.toFile()); break;
            case "ps": sink = new PrintStream(new FileOutputStream(path.toFile())); break;
            case "fw": sink = new FileWriter(path.toFile()); break;
            case "osw": sink = new OutputStreamWriter(new FileOutputStream(path.toFile())); break;
            case "bw": sink = new BufferedWriter(new FileWriter(path.toFile())); break;
            case "bwsw": sink = new BufferedWriter(new StringWriter()); break;
            case "pw": sink = new PrintWriter(path.toFile()); break;
            case "pwsw": sink = new PrintWriter(new StringWriter()); break;
            default: sink = new StringWriter(); break;
        }
        return sink;
    }

    /** The same operands on an open writer or stream, and what its file holds after. */
    static String r5open(String target, String op) throws Exception {
        Path path = path();
        Object sink = r5sink(target, path);
        String result = "ok";
        try {
            if (sink instanceof OutputStream) {
                r5bytes((OutputStream) sink, op);
            } else {
                r5chars((Writer) sink, op);
            }
        } catch (Throwable error) {
            result = exc(error);
        }
        if (sink instanceof OutputStream) {
            ((OutputStream) sink).close();
        } else {
            ((Writer) sink).close();
        }
        return result;
    }

    static String r5closed(String target, String op) throws Exception {
        Path path = path();
        Object sink = r5sink(target, path);
        if (target.equals("fost")) {
            // The call sites name `FileOutputStream` itself.
            FileOutputStream out = (FileOutputStream) sink;
            out.close();
            byte[] none = null;
            switch (op) {
                case "wint": out.write(65); break;
                case "wempty": out.write(new byte[0]); break;
                case "wnullb": out.write(none); break;
                case "wbii0off": out.write(new byte[2], 2, 0); break;
                default: out.write(new byte[] {1}); break;
            }
            return "ok";
        }
        if (sink instanceof OutputStream) {
            OutputStream out = (OutputStream) sink;
            out.close();
            r5bytes(out, op);
        } else {
            Writer out = (Writer) sink;
            out.close();
            r5chars(out, op);
        }
        return "ok";
    }

    static void r5bytes(OutputStream out, String op) throws IOException {
        byte[] none = null;
        switch (op) {
            case "wint": out.write(65); break;
            case "wempty": out.write(new byte[0]); break;
            case "wnullb": out.write(none); break;
            case "wbii0": out.write(new byte[2], 0, 0); break;
            case "wbii0off": out.write(new byte[2], 2, 0); break;
            case "wbiibad": out.write(new byte[2], 3, 0); break;
            case "wbiineg": out.write(new byte[2], -1, 1); break;
            case "wbiinull": out.write(none, 0, 0); break;
            case "wb": out.write(new byte[] {1}); break;
            case "flush": out.flush(); break;
            default: out.close(); break;
        }
    }

    static void r5chars(Writer out, String op) throws IOException {
        String none = null;
        char[] no = null;
        CharSequence nothing = null;
        switch (op) {
            case "wint": out.write(65); break;
            case "wstr": out.write("a"); break;
            case "wstrempty": out.write(""); break;
            case "wstrnull": out.write(none); break;
            case "wstrii": out.write("abc", 0, 1); break;
            case "wstrii0": out.write("abc", 0, 0); break;
            case "wstriibad": out.write("abc", -1, 1); break;
            case "wstriiover": out.write("abc", 2, 5); break;
            case "wstriinull": out.write(none, 0, 1); break;
            case "wstriineg": out.write("abc", 0, -1); break;
            case "wchars": out.write(new char[] {'a'}); break;
            case "wcharsempty": out.write(new char[0]); break;
            case "wcharsnull": out.write(no); break;
            case "wcharsii": out.write(new char[] {'a'}, 0, 1); break;
            case "wcharsii0": out.write(new char[] {'a'}, 0, 0); break;
            case "wcharsiibad": out.write(new char[] {'a'}, -1, 1); break;
            case "wcharsiinull": out.write(no, 0, 1); break;
            case "appendc": out.append('a'); break;
            case "appendcs": out.append("a"); break;
            case "appendnull": out.append(nothing); break;
            case "appendcsii": out.append("abc", 0, 1); break;
            case "appendcsiibad": out.append("abc", -1, 1); break;
            case "appendnullii": out.append(nothing, 0, 1); break;
            case "appendnulliibad": out.append(nothing, -1, 1); break;
            case "flush": out.flush(); break;
            case "newline": ((BufferedWriter) out).newLine(); break;
            default: out.close(); break;
        }
    }

    static String r5path(String shape) throws Exception {
        switch (shape) {
            case "scanner.dot": new Scanner(new File("./u1-missing.txt")); return "ok";
            case "scanner.plain": new Scanner(new File("u1-missing.txt")); return "ok";
            case "scanner.deep": new Scanner(new File("./u1-nodir/./x.txt")); return "ok";
            case "scanner.dir.dot": new Scanner(new File(new File("."), "u1-missing.txt")); return "ok";
            case "fr.dot": new FileReader("./u1-missing.txt"); return "ok";
            case "fr.cs": new FileReader(new File("./u1-missing.txt"), StandardCharsets.UTF_8); return "ok";
            case "fis.dot": new FileInputStream("./u1-missing.txt"); return "ok";
            case "walk.dot": Files.walk(Path.of("./u1-nodir")); return "ok";
            case "walk.plain": Files.walk(Path.of("u1-nodir")); return "ok";
            case "list.dot": Files.list(Path.of("./u1-nodir")); return "ok";
            case "rs.dot": return Files.readString(Path.of("./u1-missing.txt"));
            case "nbr.dot": Files.newBufferedReader(Path.of("./u1-missing.txt")); return "ok";
            default: Files.newInputStream(Path.of("./u1-missing.txt")); return "ok";
        }
    }

    static final class Chars implements CharSequence {
        public int length() { return 2; }
        public char charAt(int index) { return index == 0 ? 'o' : 'k'; }
        public CharSequence subSequence(int start, int end) { return toString().substring(start, end); }
        public String toString() { return "ok"; }
    }

    static String r5writeString(String shape) throws Exception {
        Path path = path();
        switch (shape) {
            case "sb": Files.writeString(path, new StringBuilder("hello")); break;
            case "sbuf": Files.writeString(path, new StringBuffer("hello")); break;
            case "own": Files.writeString(path, new Chars()); break;
            case "sb.utf16": Files.writeString(path, new StringBuilder("hi"), StandardCharsets.UTF_16); break;
            case "sb.append":
                Files.writeString(path, "a");
                Files.writeString(path, new StringBuilder("b"), StandardOpenOption.APPEND);
                break;
            case "sb.cs":
                Files.writeString(path, new StringBuffer("\u00e9"), StandardCharsets.ISO_8859_1,
                    StandardOpenOption.CREATE);
                break;
            case "null": {
                CharSequence none = null;
                Files.writeString(path, none);
                break;
            }
            case "list.sb": Files.write(path, List.of(new StringBuilder("x"))); break;
            case "list.sbuf": Files.write(path, List.of(new StringBuffer("x"), "y")); break;
            case "surrogate": Files.writeString(path, new StringBuilder().append('\ud800')); break;
            default: Files.writeString(path, new StringBuilder()); break;
        }
        return fileHex(path);
    }

    static String r5size(String shape) throws Exception {
        switch (shape) {
            case "sw": new StringWriter(-1); return "ok";
            case "sw0": new StringWriter(0).write("a"); return "ok";
            case "sw5": {
                StringWriter sw = new StringWriter(5);
                sw.write("abc");
                return sw.toString();
            }
            case "swmin": new StringWriter(Integer.MIN_VALUE); return "ok";
            case "baos": new ByteArrayOutputStream(-1); return "ok";
            case "baos0": new ByteArrayOutputStream(0).write(1); return "ok";
            case "baos5": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream(5);
                new OutputStreamWriter(bytes).close();
                return String.valueOf(bytes.size());
            }
            default: new ByteArrayOutputStream(Integer.MIN_VALUE); return "ok";
        }
    }

    // ---- Strings spelled like something else (`R7_ROUTES`). ----

    static String r7text(String name) {
        switch (name) {
            case "cont": return "a=one\\\n#two\n";
            case "hash": return "# comment\nkey#1=value";
            case "slash": return "a/b";
            case "url": return "http://example.org/x#y";
            case "json": return "{\"id\": \"minecraft:stone\", \"n\": 1}";
            case "id": return "minecraft:stone";
            case "tex": return "textures/block/stone.png";
            case "enum": return "enum/demo/Color#RED";
            case "typed": return "typed/x";
            case "file": return "file/config.json";
            case "klass": return "java/util/ArrayList";
            case "klasshash": return "java/util/ArrayList#3";
            case "at": return "user@host";
            case "indy": return "@indy:1";
            case "stream": return "stream/1";
            case "sbkey": return "java/lang/StringBuilder#1";
            case "path": return "path/a/b";
            case "array": return "[Ljava/lang/String;#2";
            case "payload": return "payload/demo:x";
            default: return "holder/minecraft:stone";
        }
    }

    static String r7(String shape) throws Exception {
        int dot = shape.lastIndexOf('.');
        String text = r7text(shape.substring(dot + 1));
        Path path = path();
        switch (shape.substring(0, dot)) {
            case "ws": Files.writeString(path, text); break;
            case "app":
                Files.writeString(path, "<");
                Files.writeString(path, text, StandardOpenOption.APPEND);
                break;
            case "cs": Files.writeString(path, text, StandardCharsets.UTF_16BE); break;
            case "cl.fw": {
                FileWriter out = new FileWriter(path.toFile());
                out.close();
                out.write(text, 1, 2);
                break;
            }
            case "cl.app": {
                FileWriter out = new FileWriter(path.toFile());
                out.close();
                out.append(text, 1, 3);
                break;
            }
            default: {
                BufferedWriter out = new BufferedWriter(new FileWriter(path.toFile()));
                out.close();
                out.write(text, 1, 2);
                break;
            }
        }
        return fileHex(path);
    }

    // ---- Program subclasses of the writers and streams (`R6_ROUTES`). ----

    static class Fos extends FileOutputStream {
        Fos(File file) throws IOException { super(file); }
    }

    static class Bw extends BufferedWriter {
        Bw(Writer out) { super(out); }
    }

    static class Sw extends StringWriter {}

    static class Getter extends ByteArrayOutputStream {
        int length() { return toByteArray().length; }
    }

    static String r6(String shape) throws Exception {
        if (shape.startsWith("fos.")) {
            return r6file(shape.substring("fos.".length()));
        }
        if (shape.startsWith("bw.")) {
            return r6buffered(shape.substring("bw.".length()));
        }
        if (shape.startsWith("sw.")) {
            return r6string(shape.substring("sw.".length()));
        }
        if (shape.startsWith("baos.")) {
            return r6bytes(shape.substring("baos.".length()));
        }
        if (shape.startsWith("open.")) {
            return r6open(shape.substring("open.".length()));
        }
        return r6chain(shape);
    }

    static String r6open(String shape) throws Exception {
        Path path = path();
        if (shape.equals("fos.deleted")) {
            FileOutputStream out = new FileOutputStream(path.toFile()) {};
            Files.delete(path);
            out.write(65);
            out.close();
            return String.valueOf(Files.exists(path));
        }
        if (shape.equals("fw.deleted")) {
            Writer out = new FileWriter(path.toFile()) {};
            out.write("q");
            Files.delete(path);
            out.close();
            return String.valueOf(Files.exists(path));
        }
        r5put(path, new byte[] {65, 66});
        FileInputStream in = new FileInputStream(path.toFile()) {};
        int first = new InputStreamReader(in).read();
        return first + " " + in.read();
    }

    static String r6file(String shape) throws Exception {
        Path path = path();
        byte[] ab = {65, 66};
        if (shape.equals("sub")) {
            Fos out = new Fos(path.toFile());
            out.write(ab);
            out.close();
            return fileHex(path);
        }
        if (shape.equals("os")) {
            OutputStream out = new Fos(path.toFile());
            out.write(ab);
            out.write(ab, 1, 1);
            out.close();
            return fileHex(path);
        }
        FileOutputStream out = shape.contains("anon") ? new FileOutputStream(path.toFile()) {}
            : new Fos(path.toFile());
        if (shape.startsWith("closed.")) {
            out.close();
        }
        String thrown = "";
        try {
            switch (shape) {
                case "range": out.write(ab, 0, 2); break;
                case "int": out.write(65); break;
                case "empty": out.write(new byte[0]); break;
                case "null": out.write((byte[]) null); break;
                case "nullrange": out.write(null, 0, 0); break;
                case "badrange": out.write(ab, 1, 2); break;
                case "closed.empty": out.write(new byte[0]); break;
                case "closed.range": out.write(ab, 0, 1); break;
                case "closed.int": out.write(65); break;
                case "closed.null": out.write((byte[]) null); break;
                case "rawafter": {
                    Writer writer = new OutputStreamWriter(out);
                    writer.write("a");
                    out.write(98);
                    writer.close();
                    break;
                }
                case "two": {
                    Writer first = new OutputStreamWriter(out);
                    Writer second = new OutputStreamWriter(out);
                    first.write("1");
                    second.write("2");
                    second.close();
                    first.close();
                    break;
                }
                case "osw": {
                    Writer writer = new OutputStreamWriter(out);
                    writer.write("ab");
                    writer.close();
                    break;
                }
                default: out.write(ab); break;
            }
        } catch (IOException | RuntimeException error) {
            thrown = error instanceof IndexOutOfBoundsException ? excClass(error) : exc(error);
        }
        out.close();
        return thrown + "[" + fileHex(path) + "]";
    }

    static String r6buffered(String shape) throws Exception {
        StringWriter sw = new StringWriter();
        switch (shape) {
            case "named.held": {
                Writer w = new Bw(sw);
                w.write("q");
                return "<" + sw.toString() + ">";
            }
            case "anon.held": {
                BufferedWriter w = new BufferedWriter(sw) {};
                w.write("q");
                return "<" + sw.toString() + ">";
            }
            case "sub.held": {
                Bw w = new Bw(sw);
                w.write("q");
                return "<" + sw.toString() + ">";
            }
            case "named.interleave": {
                Writer w = new Bw(sw);
                w.write("1");
                sw.write("2");
                w.close();
                return "<" + sw.toString() + ">";
            }
            case "anon.interleave": {
                BufferedWriter w = new BufferedWriter(sw) {};
                w.write("1");
                sw.write("2");
                w.close();
                return "<" + sw.toString() + ">";
            }
            case "named.flushed": {
                Writer w = new Bw(sw);
                w.write("q");
                w.flush();
                return "<" + sw.toString() + ">";
            }
            case "anon.closed": {
                BufferedWriter w = new BufferedWriter(sw) {};
                w.write("q");
                w.close();
                return "<" + sw.toString() + ">";
            }
            case "append.held": {
                Writer w = new Bw(sw);
                w.append("ab").append('c');
                return "<" + sw.toString() + ">";
            }
            case "newline.held": {
                BufferedWriter w = new Bw(sw);
                w.newLine();
                return "<" + sw.toString() + ">";
            }
            case "pw.held": {
                PrintWriter w = new PrintWriter(new BufferedWriter(sw) {});
                w.print("q");
                return "<" + sw.toString() + ">";
            }
            case "closed.write": {
                Writer w = new Bw(sw);
                w.close();
                try {
                    w.write("q");
                    return "ok";
                } catch (IOException error) {
                    return exc(error);
                }
            }
            case "override.held": {
                Writer w = new BufferedWriter(sw) {
                    public void write(String text, int off, int len) throws IOException {
                        super.write(text, off, len);
                    }
                };
                w.write("q");
                return "<" + sw.toString() + ">";
            }
            case "override.closed": {
                Writer w = new BufferedWriter(sw) {
                    public void write(String text) {}
                };
                w.close();
                try {
                    w.append("q");
                    return "ok";
                } catch (IOException error) {
                    return exc(error);
                }
            }
            case "closed.null": {
                Writer w = new Bw(sw);
                w.close();
                try {
                    w.write((String) null);
                    return "ok";
                } catch (IOException | RuntimeException error) {
                    return excClass(error);
                }
            }
            case "baos.interleave": {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                OutputStreamWriter inner = new OutputStreamWriter(bytes);
                BufferedWriter w = new BufferedWriter(inner) {};
                w.write("1");
                inner.write("2");
                w.close();
                return bytes.toString();
            }
            default: {
                BufferedWriter w = new BufferedWriter(new Bw(sw));
                w.write("q");
                w.flush();
                return "<" + sw.toString() + ">";
            }
        }
    }

    static String r6chain(String shape) throws Exception {
        ByteArrayOutputStream bytes = new ByteArrayOutputStream();
        switch (shape) {
            case "osw.anon.held": {
                Writer w = new OutputStreamWriter(bytes) {};
                w.write("q");
                return "<" + bytes.toString() + ">";
            }
            case "osw.anon.flushed": {
                Writer w = new OutputStreamWriter(bytes) {};
                w.write("q");
                w.flush();
                return "<" + bytes.toString() + ">";
            }
            case "osw.anon.interleave": {
                StringWriter sw = new StringWriter();
                BufferedWriter inner = new BufferedWriter(sw) {};
                BufferedWriter w = new BufferedWriter(inner);
                w.write("1");
                inner.write("2");
                w.close();
                return "<" + sw.toString() + ">";
            }
            case "osw.anon.twice": {
                Writer first = new OutputStreamWriter(bytes, StandardCharsets.UTF_16) {};
                Writer second = new OutputStreamWriter(bytes, StandardCharsets.UTF_16) {};
                first.write("1");
                first.flush();
                second.write("2");
                second.flush();
                return hex(bytes.toByteArray());
            }
            case "osw.anon.rawfile": {
                Path path = path();
                FileOutputStream out = new FileOutputStream(path.toFile());
                Writer w = new OutputStreamWriter(out) {};
                w.write("a");
                out.write(98);
                w.close();
                return fileHex(path);
            }
            case "osw.anon.overps": {
                PrintStream under = new PrintStream(bytes);
                Writer w = new OutputStreamWriter(under) {};
                w.write("1");
                under.print("2");
                w.flush();
                return "<" + bytes.toString() + ">";
            }
            case "ps.anon.file": {
                Path path = path();
                PrintStream w = new PrintStream(new FileOutputStream(path.toFile())) {};
                w.print("q");
                String seen = "<" + Files.readString(path) + ">";
                w.close();
                return seen;
            }
            case "fw.anon.held": {
                Path path = path();
                Writer w = new FileWriter(path.toFile()) {};
                w.write("q");
                String seen = "<" + Files.readString(path) + ">";
                w.close();
                return seen;
            }
            case "fw.anon.closed": {
                Path path = path();
                Writer w = new FileWriter(path.toFile()) {};
                w.write("q");
                w.close();
                return "<" + Files.readString(path) + ">";
            }
            case "pw.anon.held": {
                PrintWriter w = new PrintWriter(bytes) {};
                w.print("q");
                return "<" + bytes.toString() + ">";
            }
            case "pw.anon.flushed": {
                PrintWriter w = new PrintWriter(bytes) {};
                w.print("q");
                w.flush();
                return "<" + bytes.toString() + ">";
            }
            case "ps.anon.text": {
                PrintStream w = new PrintStream(bytes) {};
                w.print("q");
                return "<" + bytes.toString() + ">";
            }
            default: {
                PrintStream w = new PrintStream(bytes, false, StandardCharsets.UTF_16) {};
                w.print("q");
                w.flush();
                return hex(bytes.toByteArray());
            }
        }
    }

    static String r6string(String shape) throws Exception {
        switch (shape) {
            case "anon.tostring": {
                StringWriter w = new StringWriter() {};
                w.write("q");
                return "<" + w.toString() + ">";
            }
            case "anon.append": {
                StringWriter w = new Sw();
                w.append("ab").append('c');
                return "<" + w.toString() + ">";
            }
            case "named.buffer": {
                Sw w = new Sw();
                new PrintWriter((Writer) w).print("q");
                return "<" + w.getBuffer().toString() + ">";
            }
            case "anon.under": {
                StringWriter w = new StringWriter() {};
                new PrintWriter(w).print("q");
                return "<" + w.getBuffer() + ">";
            }
            case "override.tostring": {
                StringWriter w = new StringWriter() {
                    public String toString() { return "own " + super.toString(); }
                };
                w.write("q");
                return w.toString();
            }
            case "override.append": {
                StringWriter w = new StringWriter() {
                    public void write(String text) { super.write(text.toUpperCase()); }
                };
                w.append("q");
                return "<" + w.toString() + ">";
            }
            default: {
                StringWriter w = new StringWriter() {
                    public void write(String text) { super.write(text.toUpperCase()); }
                };
                new PrintWriter(w).print("q");
                return "<" + w.toString() + ">";
            }
        }
    }

    static String r6bytes(String shape) throws Exception {
        if (shape.equals("getter.bytes")) {
            Getter out = new Getter();
            new PrintStream(out).print("abc");
            return String.valueOf(out.length());
        }
        if (shape.equals("override.bytes")) {
            ByteArrayOutputStream out = new ByteArrayOutputStream() {
                public synchronized void write(byte[] b, int off, int len) {
                    super.write(b, off, len);
                    super.write(33);
                }
            };
            Writer w = new OutputStreamWriter(out);
            w.write("q");
            w.close();
            return hex(out.toByteArray());
        }
        ByteArrayOutputStream out = new ByteArrayOutputStream() {};
        switch (shape) {
            case "anon.rawint": {
                out.write(65);
                return hex(out.toByteArray());
            }
            case "anon.osw.held": {
                Writer w = new OutputStreamWriter(out);
                w.write("q");
                return "<" + out.toString() + ">";
            }
            case "anon.osw.flushed": {
                Writer w = new OutputStreamWriter(out);
                w.write("q");
                w.flush();
                return "<" + out.toString() + ">";
            }
            default: {
                new PrintStream(out).print("é");
                if (shape.equals("anon.tostring")) {
                    return "<" + out.toString() + ">";
                }
                if (shape.equals("anon.size")) {
                    return String.valueOf(out.size());
                }
                return hex(out.toByteArray());
            }
        }
    }
}
