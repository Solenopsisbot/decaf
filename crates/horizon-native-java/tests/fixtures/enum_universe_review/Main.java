public class Main {
  public static void main(String[] args) throws Exception {
    for (String method : new String[] { "slotAll", "slotComplement", "slotRange", "slotMapOrder", "slotAddAll", "fmlSingle", "fmlOrder", "fmlCopies", "fmlPutAllOrder" })
      System.out.println(method + "=" + demo.Probe.class.getMethod(method).invoke(null));
  }
}
