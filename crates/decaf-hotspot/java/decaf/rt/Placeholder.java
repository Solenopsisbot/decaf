package decaf.rt;

/**
 * Implemented by every generated placeholder class ({@link Placeholders}). A placeholder
 * stands for the answer of a counted host call (#705) and refuses every use the JVM lets it
 * see. The marker lets one type check tell a placeholder apart: the load-time guard on
 * {@code instanceof}, {@code checkcast} and {@code monitorenter} ({@link Placeholders#checked})
 * and the bridge's decoding of a placeholder that Java made.
 *
 * <p>It declares nothing, so a placeholder has no method of its own for mod code to call.
 */
public interface Placeholder {}
