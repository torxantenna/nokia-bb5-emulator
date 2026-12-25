package javax.microedition.lcdui;

public class Graphics {
    public static final int LEFT = 4;
    public static final int TOP = 16;
    public native void setColor(int rgb);
    public native void fillRect(int x, int y, int width, int height);
    public native void fillArc(int x, int y, int width, int height, int start, int angle);
    public native void drawString(String s, int x, int y, int anchor);
}
