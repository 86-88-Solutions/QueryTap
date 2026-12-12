import java.sql.DriverManager;

public class ConnectorJ {
    public static void main(String[] args) throws Exception {
        String ca = System.getenv("QT_CA");
        String tls = ca != null && !ca.isEmpty() ? "sslMode=REQUIRED" : "sslMode=DISABLED&allowPublicKeyRetrieval=true";
        // useServerPrepStmts sends the statement with COM_STMT_PREPARE and the value as a binary parameter.
        String url = "jdbc:mysql://127.0.0.1:" + System.getenv("QT_PORT") + "/?useServerPrepStmts=true&" + tls;
        try (var conn = DriverManager.getConnection(url, System.getenv("QT_USER"), System.getenv("QT_PASSWORD"));
             var stmt = conn.prepareStatement("select ? + 1 as answer")) {
            stmt.setInt(1, 41);
            try (var rs = stmt.executeQuery()) {
                rs.next();
                if (rs.getInt(1) != 42) throw new IllegalStateException("unexpected " + rs.getInt(1));
            }
        }
    }
}
