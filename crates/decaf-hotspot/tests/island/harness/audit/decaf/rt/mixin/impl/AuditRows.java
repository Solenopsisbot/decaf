package decaf.rt.mixin.impl;

import java.util.List;

/**
 * Harness-only access to {@code Configs.auditRow} (package-private), so the island's neighbour
 * rule reads audit rows made by Decaf's own code (tests/island/README.md). Never part of a launch.
 */
public final class AuditRows {
    private AuditRows() {}

    public static String row(String modId, String mixin, List<String> targets) {
        return Configs.auditRow(modId, mixin, targets);
    }
}
