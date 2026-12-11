import java.sql.DriverManager;

public class Jdbc {
    public static void main(String[] args) throws Exception {
        String url = "jdbc:postgresql://127.0.0.1:" + System.getenv("QT_PORT") + "/" + System.getenv("QT_DB");
        String ca = System.getenv("QT_CA");
        if (ca != null && !ca.isEmpty()) {
            url += "?sslmode=verify-full&sslrootcert=" + ca;
        }
        try (var conn = DriverManager.getConnection(url, System.getenv("QT_USER"), System.getenv("QT_PASSWORD"));
             var stmt = conn.prepareStatement("select ?::int + 1 as answer")) {
            stmt.setInt(1, 41);
            try (var rs = stmt.executeQuery()) {
                rs.next();
                if (rs.getInt(1) != 42) throw new IllegalStateException("unexpected " + rs.getInt(1));
            }
        }
    }
}
