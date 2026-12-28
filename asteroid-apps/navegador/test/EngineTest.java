package es.raul.asteroid.navegador;

import com.sun.net.httpserver.HttpServer;
import java.net.InetSocketAddress;
import java.nio.charset.StandardCharsets;

public class EngineTest {
    public static void main(String[] args) throws Exception {
        HttpServer server = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 0);
        server.createContext("/", exchange -> {
            String path = exchange.getRequestURI().getPath();
            if (path.equals("/redirect")) {
                exchange.getResponseHeaders().set("Location", "/test");
                exchange.sendResponseHeaders(302, -1);
            } else {
                boolean css = path.equals("/style.css");
                String body = css ? "p { color:#ff0000 }" :
                    "<link rel='stylesheet' href='/style.css'><p id='p'>Before</p><a href='/next'>Visit</a>"
                    + "<script>document.getElementById('p').textContent='🐶 Toby';document.title='Native';</script>";
                byte[] bytes = body.getBytes(StandardCharsets.UTF_8);
                exchange.getResponseHeaders().set("Content-Type", css ? "text/css" : "text/html");
                exchange.sendResponseHeaders(200, bytes.length);
                exchange.getResponseBody().write(bytes);
            }
            exchange.close();
        });
        server.start();
        try {
            String base = "http://127.0.0.1:" + server.getAddress().getPort();
            String home = Engine.load("about:inicio", 380, 700);
            if (!home.contains("Toby nav")) throw new AssertionError(home);
            String page = Engine.load(base + "/redirect", 380, 700);
            System.out.println(page);
            for (String part : new String[] {"Native", "🐶 Toby", "-65536", base+"/test", base+"/next"})
                if (!page.contains(part)) throw new AssertionError(part);
            if (!Engine.load("file:///example", 380, 700).contains("error")) throw new AssertionError();
        } finally { server.stop(0); }
    }
}
