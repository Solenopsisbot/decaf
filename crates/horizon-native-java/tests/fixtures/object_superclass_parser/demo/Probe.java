package demo;

import java.lang.annotation.Retention;
import java.lang.annotation.RetentionPolicy;

public class Probe {
    @Retention(RetentionPolicy.RUNTIME)
    public @interface Tag {}

    public interface HasDefault {
        default String greet() {
            return "hello-default";
        }
    }

    @Tag
    public static class Sub {}

    public static class Impl implements HasDefault {}

    public static class MyExc extends RuntimeException {}

    public static String checkInstanceof() {
        Object o = new Object();
        Object s = new Sub();
        return (s instanceof Object)
            + "|" + (o instanceof Sub)
            + "|" + (o instanceof Object)
            + "|" + (o instanceof Runnable);
    }

    public static String checkCastAndArrayStore() {
        Object[] objs = new Object[1];
        objs[0] = new Sub();
        String castErr;
        try {
            Sub bad = (Sub) new Object();
            castErr = String.valueOf(bad);
        } catch (ClassCastException e) {
            castErr = "CCE";
        }
        String storeErr;
        try {
            Object[] subs = new Sub[1];
            subs[0] = new Object();
            storeErr = "stored";
        } catch (ArrayStoreException e) {
            storeErr = "ASE";
        }
        return (objs[0] instanceof Sub) + "|" + castErr + "|" + storeErr;
    }

    public static String checkDefaultMethod() {
        Impl impl = new Impl();
        return impl.greet();
    }

    public static String checkReflection() {
        return String.valueOf(Object.class.getSuperclass())
            + "|" + Sub.class.getSuperclass().getName()
            + "|" + String.valueOf(HasDefault.class.getSuperclass())
            + "|" + String.valueOf(Object.class.getGenericSuperclass())
            + "|" + Sub.class.getGenericSuperclass().getTypeName()
            + "|" + Object.class.getAnnotations().length
            + "|" + String.valueOf(Object.class.getAnnotation(Tag.class))
            + "|" + Sub.class.getAnnotations().length
            + "|" + (Sub.class.getAnnotation(Tag.class) != null);
    }

    public static String checkExceptionMatch() {
        String caught;
        try {
            try {
                throw new MyExc();
            } catch (IllegalArgumentException e) {
                caught = "wrong";
            }
        } catch (RuntimeException e) {
            caught = e.getClass().getName();
        }
        return caught;
    }

    public static void main(String[] args) {
        System.out.println("checkInstanceof=" + checkInstanceof());
        System.out.println("checkCastAndArrayStore=" + checkCastAndArrayStore());
        System.out.println("checkDefaultMethod=" + checkDefaultMethod());
        System.out.println("checkReflection=" + checkReflection());
        System.out.println("checkExceptionMatch=" + checkExceptionMatch());
    }
}
