package kotlin;
import kotlin.jvm.functions.Function0;
// Executable Java oracle stand-in for the memoization semantics of Kotlin Lazy.
public final class LazyKt {
 public static <T> Lazy<T> lazyOf(T v){return new Lazy<T>(){public T getValue(){return v;}public boolean isInitialized(){return true;}};}
 public static <T> Lazy<T> lazy(Function0<? extends T> f){return new Lazy<T>(){T v;boolean ready; public T getValue(){if(!ready){v=f.invoke();ready=true;}return v;}public boolean isInitialized(){return ready;}};}
}
