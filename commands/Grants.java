package hosted;

import java.lang.instrument.ClassFileTransformer;
import java.lang.instrument.Instrumentation;
import java.net.URL;
import java.net.URLClassLoader;

public final class Grants {
    public static void premain(String commands, Instrumentation runtime) throws Exception {
        // Keep ASM off the game's classpath, especially when a mod loader ships its own version.
        URL jar = Grants.class.getProtectionDomain().getCodeSource().getLocation();
        URLClassLoader isolated = new URLClassLoader(new URL[]{jar}, null);
        Class<?> transformer = isolated.loadClass("hosted.CommandGrants");
        runtime.addTransformer((ClassFileTransformer) transformer.getConstructor(String.class).newInstance(commands));
    }
}
