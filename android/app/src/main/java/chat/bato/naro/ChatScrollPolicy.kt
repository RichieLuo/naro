package chat.bato.naro

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue

/** Content growth or lazy remeasurement must not take a reader back to a streaming response. */
internal class ChatScrollPolicy {
    var follow by mutableStateOf(true)
        private set

    private var returning = false

    fun userScroll(vertical: Float) {
        if (vertical > 0f) pause()
        if (vertical < 0f) returning = true
    }

    fun layout(atBottom: Boolean) {
        if (atBottom && returning) resume()
    }

    fun pause() {
        returning = false
        follow = false
    }

    fun resume() {
        returning = false
        follow = true
    }
}
