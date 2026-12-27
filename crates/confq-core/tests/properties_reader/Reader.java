import java.io.*;
import java.util.*;

/** Reads one text on each line, as four digits for each letter, and answers with what java.util.Properties makes of it. */
class Reader {
    public static void main(String[] arguments) throws IOException {
        BufferedReader input = new BufferedReader(new InputStreamReader(System.in, "US-ASCII"));
        PrintStream output = new PrintStream(new BufferedOutputStream(System.out), false, "US-ASCII");
        for (String line = input.readLine(); line != null; line = input.readLine()) {
            output.println(answer(line));
        }
        output.flush();
    }

    static String answer(String line) throws IOException {
        StringBuilder text = new StringBuilder();
        for (int at = 0; at < line.length(); at += 4) {
            text.append((char) Integer.parseInt(line.substring(at, at + 4), 16));
        }
        Properties properties = new Properties();
        try {
            properties.load(new StringReader(text.toString()));
        } catch (IllegalArgumentException problem) {
            return "broken";
        }
        TreeMap<String, String> sorted = new TreeMap<>();
        for (String key : properties.stringPropertyNames()) {
            sorted.put(digits(key), digits(properties.getProperty(key)));
        }
        StringJoiner answer = new StringJoiner(",");
        sorted.forEach((key, value) -> answer.add(key + "=" + value));
        return answer.toString();
    }

    static String digits(String text) {
        StringBuilder digits = new StringBuilder();
        for (char letter : text.toCharArray()) {
            digits.append(String.format("%04x", (int) letter));
        }
        return digits.toString();
    }
}
