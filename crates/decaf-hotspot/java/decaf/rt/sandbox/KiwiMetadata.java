package decaf.rt.sandbox;

import decaf.rt.ModClassLoader;
import java.beans.IntrospectionException;
import java.beans.PropertyDescriptor;
import java.beans.SimpleBeanInfo;
import java.util.Map;

/**
 * The public data and target properties in Kiwi 26.3.2's two metadata lists.
 * SnakeYAML's pinned MethodProperty observes the BeanInfo only by calling
 * getPropertyDescriptors immediately. Keep those descriptors private to
 * that loader. No bean discovery, customizer loading or calls on user
 * implementations of the JavaBeans interfaces.
 */
final class KiwiMetadata {
    static final Object MISS = new Object();
    private static final String READER =
            "snownee.kiwi.shadowed.org.yaml.snakeyaml.introspector.MethodProperty";
    private static final String BEAN = "snownee.kiwi.KiwiAnnotationData";
    private static final String READER_SHA =
            "043de8fa53bcd2e65b6e72ef1ff39118937c4eb9ccbbee474efec4fdfa50d146";
    private static final String BEAN_SHA =
            "ec473bca514e1824b78f8514f94ef9584fe62558e5b94736356af69e952968eb";

    private KiwiMetadata() {}
    static boolean watched(String name) {
        return READER.equals(name) || BEAN.equals(name);
    }

    private static final class Info extends SimpleBeanInfo {
        final PropertyDescriptor[] properties;
        Info(Class<?> bean) throws NoSuchMethodException, IntrospectionException {
            properties = new PropertyDescriptor[] {
                new PropertyDescriptor("class", Object.class.getMethod("getClass"), null),
                new PropertyDescriptor("data", bean.getDeclaredMethod("getData"),
                        bean.getDeclaredMethod("setData", Map.class)),
                new PropertyDescriptor("target", bean.getDeclaredMethod("getTarget"),
                        bean.getDeclaredMethod("setTarget", String.class))
            };
        }
    }

    private static final class Slot {
        volatile Info current;

        synchronized Object info(Class<?> bean) {
            if (current == null) {
                try {
                    current = new Info(bean);
                } catch (NoSuchMethodException | IntrospectionException e) {
                    return MISS;
                }
            }
            return current;
        }
    }

    private static final ClassValue<Slot> SLOTS = new ClassValue<>() {
        @Override protected Slot computeValue(Class<?> caller) { return new Slot(); }
    };

    static Object answer(Class<?> caller, boolean isStatic, String owner, String name,
                         String desc, Object[] args) {
        if (!READER.equals(caller.getName())
                || !(caller.getClassLoader() instanceof ModClassLoader loader)
                || loader.getClass().getClassLoader() != ModClassLoader.class.getClassLoader()
                || !READER_SHA.equals(loader.sourceDigest(READER))) return MISS;
        if (isStatic) {
            if (!owner.equals("java/beans/Introspector") || !name.equals("getBeanInfo")
                    || !desc.equals("(Ljava/lang/Class;)Ljava/beans/BeanInfo;")
                    || args.length != 1 || !(args[0] instanceof Class<?> bean)
                    || !BEAN.equals(bean.getName()) || bean.getClassLoader() != loader
                    || !BEAN_SHA.equals(loader.sourceDigest(BEAN))) return MISS;
            // An explicit BeanInfo can describe different properties.
            for (String path : new String[] {"snownee/kiwi/KiwiAnnotationDataBeanInfo.class",
                    "sun/beans/infos/KiwiAnnotationDataBeanInfo.class",
                    "snownee/kiwi/KiwiAnnotationDataCustomizer.class"}) {
                if (loader.getResource(path) != null) return MISS;
            }
            return SLOTS.get(caller).info(bean);
        }
        Info info = SLOTS.get(caller).current;
        if (info == null || args.length == 0) return MISS;
        if (args[0] == info && args.length == 1 && owner.equals("java/beans/BeanInfo")
                && name.equals("getPropertyDescriptors")
                && desc.equals("()[Ljava/beans/PropertyDescriptor;")) {
            return info.properties.clone();
        }
        for (PropertyDescriptor field : info.properties) {
            if (args[0] != field) continue;
            if (owner.equals("java/beans/FeatureDescriptor") && name.equals("getValue")
                    && desc.equals("(Ljava/lang/String;)Ljava/lang/Object;") && args.length == 2
                    && "transient".equals(args[1])) return field.getValue("transient");
            if (!owner.equals("java/beans/PropertyDescriptor") || args.length != 1) return MISS;
            return switch (name + desc) {
                case "getPropertyType()Ljava/lang/Class;" -> field.getPropertyType();
                case "getReadMethod()Ljava/lang/reflect/Method;" -> field.getReadMethod();
                case "getWriteMethod()Ljava/lang/reflect/Method;" -> field.getWriteMethod();
                case "getName()Ljava/lang/String;" -> field.getName();
                default -> MISS;
            };
        }
        return MISS;
    }
}
