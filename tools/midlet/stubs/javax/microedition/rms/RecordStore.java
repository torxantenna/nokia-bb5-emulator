package javax.microedition.rms;

public class RecordStore {
    public static native RecordStore openRecordStore(String name, boolean create) throws RecordStoreException;
    public native void closeRecordStore() throws RecordStoreException;
    public native int getNumRecords() throws RecordStoreException;
    public native int addRecord(byte[] data, int offset, int length) throws RecordStoreException;
    public native byte[] getRecord(int id) throws RecordStoreException;
    public native void setRecord(int id, byte[] data, int offset, int length) throws RecordStoreException;
}
