package javax.microedition.media;

public final class Manager {
    public static native void playTone(int note, int milliseconds, int volume) throws MediaException;
}
