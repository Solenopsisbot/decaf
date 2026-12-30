package decaf.rt.sandbox;
import decaf.rt.ModClassLoader;
import java.beans.*;
import java.util.*;
import java.lang.reflect.Method;
public class MetadataProbe {
    /** A loader for {@code try}: the loader itself is not {@code AutoCloseable}, as Knot is not. */
    private static final class Loader extends ModClassLoader implements AutoCloseable {
        Loader(String[] jars, String facts, ClassLoader parent) throws java.io.IOException {
            super(jars, facts, parent);
        }
    }

    static final String READER = "snownee.kiwi.shadowed.org.yaml.snakeyaml.introspector.MethodProperty";
    static final String BEAN = "snownee.kiwi.KiwiAnnotationData";
    static final String API = "java/beans/Introspector";
    static final String INFO = "(Ljava/lang/Class;)Ljava/beans/BeanInfo;";
    static final String FIELDS = "()[Ljava/beans/PropertyDescriptor;";
    static Object query(Class<?> reader, Class<?> type) {
        return KiwiMetadata.answer(reader,true,API,"getBeanInfo",INFO,new Object[]{type});
    }
    static Object read(Class<?> reader, String cls,String member,String desc,Object...args) {
        return KiwiMetadata.answer(reader,false,"java/beans/"+cls,member,desc,args);
    }
    static int checks;
    static void check(Object got,Object wanted) {
        if (!Objects.equals(got,wanted)) throw new AssertionError(got+" vs "+wanted);
        checks++;
    }
    public static void main(String[] argv) throws Exception {
        var parent = MetadataProbe.class.getClassLoader();
        try (var loader = new Loader(new String[]{argv[0]},argv[1],parent);
             var other = new Loader(new String[]{argv[0]},argv[1],parent)) {
            Class<?> reader = loader.loadClass(READER);
            Class<?> bean = loader.loadClass(BEAN);
            Class<?> otherReader = other.loadClass(READER);
            Class<?> otherBean = other.loadClass(BEAN);
            Object miss=KiwiMetadata.MISS;
            check(query(MetadataProbe.class,bean),miss);
            check(query(reader,otherBean),miss);
            check(query(reader,Object.class),miss);
            check(query(reader,reader),miss);
            check(KiwiMetadata.answer(reader,true,API,"getBeanInfo","(Ljava/lang/Class;I)Ljava/beans/BeanInfo;",new Object[]{bean,0}),miss);
            Object info=query(reader,bean);
            if (info==miss) throw new AssertionError("no info "+loader.sourceDigest(READER)+" "+loader.sourceDigest(BEAN));
            check(query(reader,bean),info);
            check(read(reader,"BeanInfo","getBeanDescriptor","()Ljava/beans/BeanDescriptor;",info),miss);
            check(read(otherReader,"BeanInfo","getPropertyDescriptors",FIELDS,info),miss);
            var fields=(PropertyDescriptor[])read(reader,"BeanInfo","getPropertyDescriptors",FIELDS,info);
            var jdk=Introspector.getBeanInfo(bean).getPropertyDescriptors();
            check(jdk.length,3);
            check(fields.length,jdk.length);
            for(int i=0;i<fields.length;i++) {
                var field=fields[i];
                var ref=jdk[i];
                String d="PropertyDescriptor";
                check(read(reader,d,"getName","()Ljava/lang/String;",field),ref.getName());
                check(read(reader,d,"getPropertyType","()Ljava/lang/Class;",field),ref.getPropertyType());
                check(read(reader,d,"getReadMethod","()Ljava/lang/reflect/Method;",field),ref.getReadMethod());
                check(read(reader,d,"getWriteMethod","()Ljava/lang/reflect/Method;",field),ref.getWriteMethod());
                check(read(reader,"FeatureDescriptor","getValue","(Ljava/lang/String;)Ljava/lang/Object;",field,"transient"),ref.getValue("transient"));
                check(read(reader,"FeatureDescriptor","getValue","(Ljava/lang/String;)Ljava/lang/Object;",field,"other"),miss);
                check(read(reader,d,"setWriteMethod","(Ljava/lang/reflect/Method;)V",field,null),miss);
                check(read(reader,d,"getPropertyType","()Ljava/lang/Class;",ref),miss);
                check(read(otherReader,d,"getPropertyType","()Ljava/lang/Class;",field),miss);
                if (field.getWriteMethod()!=null) {
                    Object obj=bean.getConstructor().newInstance();
                    Object v=field.getName().equals("target") ? "abc" : Map.of("a","b");
                    field.getWriteMethod().invoke(obj,v);
                    check(field.getReadMethod().invoke(obj),v);
                }
                System.out.println(field.getName()+" "+field.getReadMethod().toGenericString());
            }
        }
        System.out.println(checks+" passed");
    }
}
