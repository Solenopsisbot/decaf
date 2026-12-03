package demo;
import java.util.*;
import unknown.Source;

public final class FactoryProbe {
    public static String copyNullable() {
        try {
            return Integer.toString(List.copyOf(Arrays.asList(new Object[]{Source.nullValue()})).size());
        } catch (NullPointerException expected) {
            return "null-element";
        }
    }
    public static String ofNullableArray() {
        try {
            return Integer.toString(List.of(new Object[]{Source.nullValue()}).size());
        } catch (NullPointerException expected) {
            return "null-element";
        }
    }
    public static void main(String[] args) {
        System.out.println("copyNullable=" + copyNullable());
        System.out.println("ofNullableArray=" + ofNullableArray());
    }
}
