package java.lang;

public class Object {
    public native int hashCode();
    public boolean equals(Object other) { return this == other; }
    public String toString() { return null; }
}
