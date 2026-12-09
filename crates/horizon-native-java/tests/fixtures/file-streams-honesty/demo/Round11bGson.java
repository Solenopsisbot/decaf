package demo;

import com.google.gson.Gson;
import com.google.gson.JsonParser;
import com.google.gson.reflect.TypeToken;
import java.io.*;
import java.nio.file.*;
import java.util.Map;

/**
 * Fileio round 11b (B1): a `FileReader` opened over `{"v":1}`, then a write-open that saves
 * `{"v":2}` over it (round 11 answers that open, and retires the reader). Gson and `JsonParser`
 * then read the reader. JDK 25.0.4.1 with gson-2.14.0 reads the new bytes from the reader's
 * position (0): `2`, `{v=2}`, `{"v":2}`, `{"v":2}`. The model does not follow that position, so
 * each read is counted. `open` is the control: no write-open, `1`, exact.
 */
public class Round11bGson {
  public static class Cfg { int v; }

  static FileReader retired(String name) throws IOException {
    Files.createDirectories(Path.of("hon11b"));
    Path p = Path.of("hon11b", name);
    Files.writeString(p, "{\"v\":1}");
    FileReader reader = new FileReader(p.toFile());
    try (var w = new FileWriter(p.toFile())) { w.write("{\"v\":2}"); }
    return reader;
  }

  public static String open() throws IOException {
    Files.createDirectories(Path.of("hon11b"));
    Path p = Path.of("hon11b", "open.json");
    Files.writeString(p, "{\"v\":1}");
    try (FileReader reader = new FileReader(p.toFile())) {
      return String.valueOf(new Gson().fromJson(reader, Cfg.class).v);
    }
  }
  public static String fromJsonClass() throws IOException {
    return String.valueOf(new Gson().fromJson(retired("c.json"), Cfg.class).v);
  }
  public static String fromJsonToken() throws IOException {
    Map<String, Integer> map = new Gson().fromJson(retired("t.json"), new TypeToken<Map<String, Integer>>() {});
    return String.valueOf(map);
  }
  public static String parseReader() throws IOException {
    return String.valueOf(JsonParser.parseReader(retired("p.json")));
  }
  @SuppressWarnings("deprecation")
  public static String parseInstance() throws IOException {
    return String.valueOf(new JsonParser().parse(retired("i.json")));
  }

  public static void main(String[] args) throws Exception {
    for (String name : new String[] {"open", "fromJsonClass", "fromJsonToken", "parseReader", "parseInstance"}) {
      System.out.println(name + "=" + Round11bGson.class.getMethod(name).invoke(null));
    }
  }
}
