package fixture;
import java.util.*;
import java.io.*;
import snownee.kiwi.build.KiwiMetadataParser;

public class Mod {
    static final String EXPECTED = "BEFORE_ORACLE";

    static String value(Object o) {
        if (o == null) return "-";
        if (o instanceof Map<?,?> map) {
            var entries = new TreeMap<String,String>();
            map.forEach((k,v) -> entries.put(value(k),value(v)));
            return entries.toString();
        }
        if (o instanceof List<?> list) {
            var elements = new ArrayList<String>();
            for (Object v:list) elements.add(value(v));
            return elements.toString();
        }
        return o.getClass().getName()+":"+o.toString().length()+":"+o;
    }
    static String parse() throws Exception {
        KiwiMetadataParser parser = new KiwiMetadataParser();
        var rows = new ArrayList<String>();
        for (String key: new String[]{"kiwi","snowrealmagic"}) {
            try (var input = Mod.class.getResourceAsStream("/"+key+".kiwi.yaml")) {
                if (input==null) throw new AssertionError("input missing");
                var document=parser.load(input);
                for(var entry:new TreeMap<>(document.map()).entrySet()) {
                    int i=0;
                    for(var bean:entry.getValue())
                        rows.add(key+"/"+entry.getKey()+"/"+i+++" "+value(bean.getTarget())+" "+value(bean.getData()));
                }
            }
        }
        if (rows.size()!=30) throw new AssertionError("Got "+rows.size()+" rows");
        return String.join("\n",rows);
    }
    public static void main(String[] args) throws Exception { System.out.print(parse()); }
    public void onInitialize() throws Exception {
        String actual=parse();
        if(!EXPECTED.equals(actual)) throw new AssertionError("mismatch: "+actual);
    }
}
