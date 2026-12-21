package org.exm.hdskins;

import java.lang.instrument.ClassFileTransformer;
import java.lang.instrument.Instrumentation;
import java.security.ProtectionDomain;

/**
 * Легкий Java-агент EXMLauncher (0 зовнішніх залежностей, Java 8..25).
 * Знімає жорстку перевірку 64x64 у SkinTextureDownloader.processLegacySkin,
 * дозволяючи ванільному та модованому Minecraft (включно з 26.4) рендерити
 * HD-скіни 128x128 / 256x256 / 512x512 без сторонніх модів.
 */
public final class ExmHdSkinsAgent {
    private static volatile boolean patched = false;

    public static void premain(String agentArgs, Instrumentation inst) {
        inst.addTransformer(new SkinDownloaderTransformer(), false);
    }

    private static final class SkinDownloaderTransformer implements ClassFileTransformer {
        @Override
        public byte[] transform(
                ClassLoader loader,
                String className,
                Class<?> classBeingRedefined,
                ProtectionDomain protectionDomain,
                byte[] classfileBuffer
        ) {
            if (patched || classfileBuffer == null || className == null) {
                return null;
            }
            // Швидкий фільтр: сучасний (26.x / Yarn / Mojmap) або обфускований клієнтський клас
            boolean likelyTarget = className.contains("SkinTextureDownloader")
                    || className.contains("PlayerSkinTexture")
                    || containsAscii(classfileBuffer, "Discarding incorrectly sized");
            if (!likelyTarget) {
                return null;
            }

            byte[] out = patchProcessLegacySkin(classfileBuffer);
            if (out != null) {
                patched = true;
                System.out.println("[EXMLauncher] HD Skins Agent: enabled HD skin support in " + className);
            }
            return out;
        }
    }

    /**
     * Шукає у байткоді класичну перевірку:
     *   bipush 64 (10 40)
     *   if_icmpne -> errTarget (a0 d1_hi d1_lo)
     *   iload_X   (1a..1d або 15 idx)
     *   bipush 32 (10 20)
     *   if_icmpeq -> okTarget  (9f d2_hi d2_lo)
     *   iload_X   (1a..1d або 15 idx)
     *   bipush 64 (10 40)
     *   if_icmpeq -> okTarget  (9f d3_hi d3_lo)
     * і замінює гілку помилки `errTarget..okTarget` на `aload_0; areturn; nop...`,
     * залишаючи StackMapTable, maxStack, ExceptionTable і 64x64/64x32 логіку на 100% незмінними.
     */
    static byte[] patchProcessLegacySkin(byte[] buf) {
        int len = buf.length;
        for (int i = 0; i < len - 24; i++) {
            // bipush 64; if_icmpne
            if (buf[i] != 0x10 || buf[i + 1] != 0x40 || (buf[i + 2] & 0xFF) != 0xA0) {
                continue;
            }
            int posIf1 = i + 2;
            int delta1 = readShort(buf, posIf1 + 1);
            int errTarget = posIf1 + delta1;

            int p = posIf1 + 3;
            p = skipIload(buf, p);
            if (p < 0 || p + 6 >= len) {
                continue;
            }
            // bipush 32; if_icmpeq
            if (buf[p] != 0x10 || buf[p + 1] != 0x20 || (buf[p + 2] & 0xFF) != 0x9F) {
                continue;
            }
            int posIf2 = p + 2;
            int okTarget1 = posIf2 + readShort(buf, posIf2 + 1);

            int p2 = posIf2 + 3;
            p2 = skipIload(buf, p2);
            if (p2 < 0 || p2 + 6 >= len) {
                continue;
            }
            // bipush 64; if_icmpeq
            if (buf[p2] != 0x10 || buf[p2 + 1] != 0x40 || (buf[p2 + 2] & 0xFF) != 0x9F) {
                continue;
            }
            int posIf3 = p2 + 2;
            int okTarget2 = posIf3 + readShort(buf, posIf3 + 1);

            if (okTarget1 != okTarget2) {
                continue;
            }
            if (errTarget <= posIf3 || okTarget1 <= errTarget + 4 || okTarget1 - errTarget > 96) {
                continue;
            }
            if (okTarget1 >= len) {
                continue;
            }
            // На початку гілки помилки стоїть aload_0 (0x2A) -> close() або throw
            if (buf[errTarget] != 0x2A) {
                continue;
            }

            byte[] patchedBuf = buf.clone();
            // Ставимо nop на errTarget..(okTarget1 - 2), а в самому кінці блоку перед StackMapFrame(okTarget1)
            // ставимо `aload_0; areturn` — тоді після `areturn` одразу йде існуючий StackMapFrame (100% валідно для -Xverify:all!).
            for (int j = errTarget; j < okTarget1 - 2; j++) {
                patchedBuf[j] = 0x00;                // nop
            }
            patchedBuf[okTarget1 - 2] = 0x2A;        // aload_0 (NativeImage)
            patchedBuf[okTarget1 - 1] = (byte) 0xB0; // areturn
            return patchedBuf;
        }
        return null;
    }

    private static int skipIload(byte[] buf, int p) {
        if (p >= buf.length) {
            return -1;
        }
        int op = buf[p] & 0xFF;
        if (op >= 0x1A && op <= 0x1D) { // iload_0 .. iload_3
            return p + 1;
        }
        if (op == 0x15 && p + 1 < buf.length) { // iload <index>
            return p + 2;
        }
        return -1;
    }

    private static int readShort(byte[] buf, int off) {
        return (short) (((buf[off] & 0xFF) << 8) | (buf[off + 1] & 0xFF));
    }

    private static boolean containsAscii(byte[] haystack, String needle) {
        byte[] n = needle.getBytes(java.nio.charset.StandardCharsets.US_ASCII);
        outer:
        for (int i = 0; i <= haystack.length - n.length; i++) {
            for (int j = 0; j < n.length; j++) {
                if (haystack[i + j] != n[j]) {
                    continue outer;
                }
            }
            return true;
        }
        return false;
    }
}
