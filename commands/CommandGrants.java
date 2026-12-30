package hosted;

import java.lang.instrument.ClassFileTransformer;
import java.security.ProtectionDomain;
import org.objectweb.asm.*;
import static org.objectweb.asm.Opcodes.*;

/** Only mark top-level literals. Argument predicates, subcommands and operator status are unchanged. */
public final class CommandGrants implements ClassFileTransformer {
    private static final String TREE = "com/mojang/brigadier/tree/";
    private static final String NODE = TREE + "CommandNode";
    private static final String FLAG = "hostedPublicCommand";
    private final String[] commands;

    public CommandGrants(String commands) {
        this.commands = commands.split(",");
    }

    @Override public byte[] transform(ClassLoader loader, String name, Class<?> type,
                                     ProtectionDomain domain, byte[] bytes) {
        if (!NODE.equals(name)) return null;
        ClassReader reader = new ClassReader(bytes);
        ClassWriter writer = new ClassWriter(reader, ClassWriter.COMPUTE_MAXS);
        writer.visitField(ACC_PRIVATE, FLAG, "Z", null, null).visitEnd();
        reader.accept(new ClassVisitor(ASM9, writer) {
            @Override public MethodVisitor visitMethod(int flags, String method, String desc,
                                                      String signature, String[] errors) {
                MethodVisitor out = super.visitMethod(flags, method, desc, signature, errors);
                if (method.equals("addChild") && desc.equals("(L" + NODE + ";)V")) {
                    return new MethodVisitor(ASM9, out) {
                        @Override public void visitCode() {
                            super.visitCode();
                            visitVarInsn(ALOAD, 1);
                            visitVarInsn(ALOAD, 0);
                            visitTypeInsn(INSTANCEOF, TREE + "RootCommandNode");
                            visitVarInsn(ALOAD, 1);
                            visitTypeInsn(INSTANCEOF, TREE + "LiteralCommandNode");
                            visitInsn(IAND);
                            visitInsn(ICONST_0);
                            for (String command : commands) {
                                visitLdcInsn(command);
                                visitVarInsn(ALOAD, 1);
                                visitMethodInsn(INVOKEVIRTUAL, NODE, "getName", "()Ljava/lang/String;", false);
                                visitMethodInsn(INVOKEVIRTUAL, "java/lang/String", "equals", "(Ljava/lang/Object;)Z", false);
                                visitInsn(IOR);
                            }
                            visitInsn(IAND);
                            visitFieldInsn(PUTFIELD, NODE, FLAG, "Z");
                        }
                    };
                }
                if (method.equals("canUse") && desc.equals("(Ljava/lang/Object;)Z")) {
                    return new MethodVisitor(ASM9, out) {
                        @Override public void visitInsn(int opcode) {
                            if (opcode == IRETURN) {
                                visitVarInsn(ALOAD, 0);
                                visitFieldInsn(GETFIELD, NODE, FLAG, "Z");
                                super.visitInsn(IOR);
                            }
                            super.visitInsn(opcode);
                        }
                    };
                }
                return out;
            }
        }, 0);
        return writer.toByteArray();
    }
}
