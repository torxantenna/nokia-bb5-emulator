import javax.microedition.lcdui.Canvas;
import javax.microedition.lcdui.Display;
import javax.microedition.lcdui.Graphics;
import javax.microedition.media.Manager;
import javax.microedition.media.MediaException;
import javax.microedition.midlet.MIDlet;
import javax.microedition.rms.RecordStore;
import javax.microedition.rms.RecordStoreException;

/** Tries what a small game needs: drawing, time, keys, tones, shaking, and a record that outlives the program. */
public class Check extends MIDlet implements Runnable {
    private Screen screen;
    private volatile boolean running;

    protected void startApp() {
        if (screen == null) {
            screen = new Screen(starts(), Display.getDisplay(this));
        }
        Display.getDisplay(this).setCurrent(screen);
        running = true;
        new Thread(this).start();
    }

    protected void pauseApp() {
        running = false;
    }

    protected void destroyApp(boolean unconditional) {
        running = false;
    }

    public void run() {
        while (running && !screen.done) {
            screen.step();
            screen.repaint();
            screen.serviceRepaints();
            Thread.yield();
        }
        if (screen.done) {
            notifyDestroyed();
        }
    }

    /** Count this start, in the program's record store. */
    private static int starts() {
        try {
            RecordStore store = RecordStore.openRecordStore("starts", true);
            try {
                if (store.getNumRecords() == 0) {
                    store.addRecord(new byte[] {1}, 0, 1);
                    return 1;
                }
                byte[] count = store.getRecord(1);
                count[0]++;
                store.setRecord(1, count, 0, 1);
                return count[0];
            } finally {
                store.closeRecordStore();
            }
        } catch (RecordStoreException e) {
            return -1;
        }
    }

    // Strings are joined with StringBuffer: "+" would need StringBuilder, which the phone lacks.
    private static final class Screen extends Canvas {
        private static final int[] BARS = {0xff0000, 0xffff00, 0x00ff00, 0x00ffff, 0x0000ff, 0xff00ff};
        private final int starts;
        private final Display display;
        private int x, by = 3, frames, rate, key;
        private long since = System.currentTimeMillis();
        private String tone = "press 5";
        volatile boolean done;

        Screen(int starts, Display display) {
            this.starts = starts;
            this.display = display;
        }

        void step() {
            x += by;
            if (x < 0 || x > getWidth() - 20) {
                by = -by;
                x += 2 * by;
            }
            frames++;
            long now = System.currentTimeMillis();
            if (now - since >= 2000) {
                rate = (int) (frames * 10000L / (now - since));
                frames = 0;
                since = now;
            }
        }

        protected void paint(Graphics g) {
            int w = getWidth(), h = getHeight();
            g.setColor(0x202040);
            g.fillRect(0, 0, w, h);
            for (int i = 0; i < BARS.length; i++) {
                g.setColor(BARS[i]);
                g.fillRect(i * w / BARS.length, 0, w / BARS.length + 1, 20);
            }
            g.setColor(0xffffff);
            line(g, 30, "Starts: ", String.valueOf(starts));
            line(g, 55, "Key: ", String.valueOf(key));
            line(g, 80, "Tone: ", tone);
            line(g, 105, "Frames per 10 s: ", String.valueOf(rate));
            line(g, 130, "0 ends", "");
            g.setColor(0xff8000);
            g.fillArc(x, h - 30, 20, 20, 0, 360);
        }

        private static void line(Graphics g, int y, String name, String value) {
            g.drawString(new StringBuffer(name).append(value).toString(), 5, y, Graphics.TOP | Graphics.LEFT);
        }

        protected void keyPressed(int code) {
            key = code;
            if (code == KEY_NUM0) {
                done = true;
            } else if (code == KEY_NUM7) {
                display.vibrate(1000);
            } else if (code == KEY_NUM5) {
                try {
                    Manager.playTone(69, 1000, 100);
                    tone = "440 Hz";
                } catch (MediaException e) {
                    tone = "refused";
                }
            }
        }
    }
}
