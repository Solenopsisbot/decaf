package decaf.rt.sandbox;

import java.net.Authenticator;
import java.net.CookieHandler;
import java.net.ProxySelector;
import java.net.http.HttpClient;
import java.net.http.HttpRequest;
import java.net.http.HttpResponse;
import java.time.Duration;
import java.util.Objects;
import java.util.Optional;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.Executor;
import javax.net.ssl.SSLContext;
import javax.net.ssl.SSLParameters;

/** HttpClient's inert builder state. A stock JDK client starts a selector when built. */
final class OfflineHttpClient extends HttpClient {
    private final Builder data;

    private OfflineHttpClient(Builder data) {
        this.data = data;
    }

    static HttpClient.Builder builder() { return new Builder(); }

    static final class Builder implements HttpClient.Builder {
        private CookieHandler cookies;
        private Duration timeout;
        private Redirect redirects = Redirect.NEVER;
        private ProxySelector proxy;
        private SSLContext context;
        private SSLParameters parameters;
        private Authenticator auth;
        private Version version = Version.HTTP_2;
        private Executor executor;

        Builder() {}

        Builder(Builder source) {
            cookies = source.cookies;
            timeout = source.timeout;
            redirects = source.redirects;
            proxy = source.proxy;
            context = source.context;
            parameters = source.parameters;
            auth = source.auth;
            version = source.version;
            executor = source.executor;
        }

        @Override public Builder cookieHandler(CookieHandler value) { cookies = Objects.requireNonNull(value); return this; }
        @Override public Builder connectTimeout(Duration value) {
            if (value.isNegative() || value.isZero()) throw new IllegalArgumentException("Invalid duration: " + value);
            timeout = value;
            return this;
        }
        @Override public Builder followRedirects(Redirect value) { redirects = Objects.requireNonNull(value); return this; }
        @Override public Builder proxy(ProxySelector value) { proxy = Objects.requireNonNull(value); return this; }
        @Override public Builder sslContext(SSLContext value) { context = Objects.requireNonNull(value); return this; }
        @Override public Builder sslParameters(SSLParameters value) {
            parameters = Objects.requireNonNull(value);
            return this;
        }
        @Override public Builder authenticator(Authenticator value) { auth = Objects.requireNonNull(value); return this; }
        @Override public Builder version(Version value) { version = Objects.requireNonNull(value); return this; }
        @Override public Builder executor(Executor value) { executor = Objects.requireNonNull(value); return this; }
        @Override public Builder priority(int priority) {
            if (priority < 1 || priority > 256) throw new IllegalArgumentException("invalid priority: " + priority);
            return this;
        }
        @Override public HttpClient build() { return new OfflineHttpClient(new Builder(this)); }
    }

    @Override public Optional<CookieHandler> cookieHandler() { return Optional.ofNullable(data.cookies); }
    @Override public Optional<Duration> connectTimeout() { return Optional.ofNullable(data.timeout); }
    @Override public Redirect followRedirects() { return data.redirects; }
    @Override public Optional<ProxySelector> proxy() { return Optional.ofNullable(data.proxy); }
    @Override public Optional<Authenticator> authenticator() { return Optional.ofNullable(data.auth); }
    @Override public Version version() { return data.version; }
    @Override public Optional<Executor> executor() { return Optional.ofNullable(data.executor); }
    @Override public SSLContext sslContext() {
        if (data.context == null) Boundary.count("java/net/http/HttpClient", "sslContext", "()Ljavax/net/ssl/SSLContext;");
        return data.context;
    }

    @Override public SSLParameters sslParameters() {
        if (data.parameters == null) Boundary.count("java/net/http/HttpClient", "sslParameters", "()Ljavax/net/ssl/SSLParameters;");
        return data.parameters;
    }

    @Override public <T> HttpResponse<T> send(HttpRequest r, HttpResponse.BodyHandler<T> b) {
        Boundary.count("java/net/http/HttpClient", "send",
                "(Ljava/net/http/HttpRequest;Ljava/net/http/HttpResponse$BodyHandler;)Ljava/net/http/HttpResponse;");
        return null;
    }
    @Override public <T> CompletableFuture<HttpResponse<T>> sendAsync(HttpRequest r, HttpResponse.BodyHandler<T> b) {
        Boundary.count("java/net/http/HttpClient", "sendAsync",
                "(Ljava/net/http/HttpRequest;Ljava/net/http/HttpResponse$BodyHandler;)Ljava/util/concurrent/CompletableFuture;");
        return null;
    }
    @Override public <T> CompletableFuture<HttpResponse<T>> sendAsync(HttpRequest r, HttpResponse.BodyHandler<T> b,
            HttpResponse.PushPromiseHandler<T> p) {
        Boundary.count("java/net/http/HttpClient", "sendAsync",
                "(Ljava/net/http/HttpRequest;Ljava/net/http/HttpResponse$BodyHandler;Ljava/net/http/HttpResponse$PushPromiseHandler;)Ljava/util/concurrent/CompletableFuture;");
        return null;
    }
}
