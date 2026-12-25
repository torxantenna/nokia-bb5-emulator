package java.lang;

public class Thread implements Runnable {
    public Thread(Runnable target) { }
    public native void start();
    public void run() { }
    public static native void yield();
}
