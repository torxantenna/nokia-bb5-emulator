package javax.microedition.lcdui;

public abstract class Canvas extends Displayable {
    public static final int KEY_NUM0 = 48;
    public static final int KEY_NUM5 = 53;
    protected abstract void paint(Graphics g);
    protected void keyPressed(int code) { }
    public final native void repaint();
    public final native void serviceRepaints();
}
