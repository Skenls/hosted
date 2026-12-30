import com.mojang.brigadier.CommandDispatcher;
import static com.mojang.brigadier.builder.LiteralArgumentBuilder.literal;

public class Commands {
    public static void main(String[] args) throws Exception {
        CommandDispatcher<Object> d = new CommandDispatcher<>();
        d.register(literal("tp").requires(s -> false).executes(c -> 1));
        d.register(literal("op").requires(s -> false).executes(c -> 2));
        d.register(literal("other").then(literal("tp").requires(s -> false)));
        if (d.execute("tp", "visitor") != 1 || d.getRoot().getChild("op").canUse("visitor")
            || d.getRoot().getChild("other").getChild("tp").canUse("visitor")) throw new AssertionError();
        System.out.println("Brigadier grants passed");
    }
}
