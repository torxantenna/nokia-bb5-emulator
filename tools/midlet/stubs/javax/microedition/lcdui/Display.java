package javax.microedition.lcdui;

import javax.microedition.midlet.MIDlet;

public class Display {
    public static native Display getDisplay(MIDlet m);
    public native void setCurrent(Displayable next);
    public native boolean vibrate(int ms);
}
